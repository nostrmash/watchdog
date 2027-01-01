use super::*;
use cgka_traits::storage::MessageStorage;

pub(super) fn native_output_id(storage: &impl MessageStorage, input: &TransportMessage) -> String {
    let row = storage.get_message(&input.id).unwrap();
    let wire = cgka_traits::message::StoredMessagePayload::decode(&row.payload).unwrap();
    hex::encode(sha2::Sha256::digest(&wire.as_openmls_wire().unwrap().payload))
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn scheduled_replay_resumes_and_settles_without_page_commands() {
    scheduled_fixture(Scenario::Replay).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn ordinary_mwil_alert_publishes_chat_and_push_through_d1() {
    scheduled_fixture(Scenario::Ordinary).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn account_inbox_welcome_survives_relay_loss_and_restart() {
    scheduled_fixture(Scenario::Welcome).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn repeated_output_commit_failures_preserve_order_and_independent_progress() {
    scheduled_fixture(Scenario::Repeated).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn replacement_consent_reopens_the_installed_epoch_on_the_scheduler_route() {
    scheduled_fixture(Scenario::Replacement).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn removed_copy_releases_previously_accepted_inputs_to_autonomous_custody() {
    scheduled_fixture(Scenario::Repair).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn second_native_removal_remains_owned_during_incomplete_refused_repair() {
    scheduled_fixture(Scenario::RepeatedRemoval).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn native_removed_ring_evicts_oldest_and_resumes_released_inputs_after_rejoin() {
    scheduled_fixture(Scenario::NativeRing).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn ordinary_mwil_establishment_reuses_the_committed_welcome_after_restart() {
    scheduled_fixture(Scenario::Outbound).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn replacement_refuses_a_group_with_an_unsettled_publication() {
    scheduled_fixture(Scenario::PublicationFence).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn terminal_forget_commits_without_history_and_recovers_cleanup_after_restart() {
    scheduled_fixture(Scenario::Terminal).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn recovery_proof_survives_lost_response_and_unrelated_commit() {
    scheduled_fixture(Scenario::Selector).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn active_deferred_quota_tracks_signed_input_across_rollback_and_restart() {
    scheduled_fixture(Scenario::DeferredQuota).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn incoming_native_removal_retires_deferred_rows_atomically() {
    scheduled_fixture(Scenario::DeferredRemoval).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn confirmation_skips_sent_chats_when_selecting_staged_welcomes() {
    scheduled_fixture(Scenario::StagedWelcomeSearch).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn confirmation_retires_more_than_128_native_staged_welcomes() {
    scheduled_fixture(Scenario::StagedWelcomeTransition).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn scheduler_recovers_large_staged_welcome_receipt_after_lost_reply() {
    scheduled_fixture(Scenario::StagedWelcomeAutonomous).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn confirmation_promotes_matching_origin_native_welcomes_over_byte_limit() {
    scheduled_fixture(Scenario::MatchingWelcomes).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn full_images_capture_and_restore_distinct_large_histories() {
    scheduled_fixture(Scenario::FullImages).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn scheduler_recovers_matching_origin_welcomes_after_lost_receipt() {
    scheduled_fixture(Scenario::MatchingWelcomesAuto).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn full_image_preserves_owned_deferred_inputs_until_protocol_progress() {
    scheduled_fixture(Scenario::FullDeferred).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn contested_native_fork_after_65_processed_application_witnesses() {
    scheduled_fixture(Scenario::ContestedWitnesses).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn dense_competing_commit_graph_reaches_a_canonical_disposition() {
    scheduled_fixture(Scenario::DenseCommitGraph).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn native_execution_yield_recovers_frozen_pass_after_cold_reopen() {
    scheduled_fixture(Scenario::NativeYield).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn late_commit_buffered_in_custody_stays_runnable_after_reopen() {
    scheduled_fixture(Scenario::BufferedCustody).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn stock_leaf_capabilities_preserve_an_inbound_self_remove_without_authoring() {
    scheduled_fixture(Scenario::IncomingProposals).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn peer_admin_commit_consumes_authenticated_remove_proposals_by_reference() {
    scheduled_fixture(Scenario::IncomingRemovals).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn cold_application_ingress_with_65_admitted_native_proposals() {
    scheduled_fixture(Scenario::ProposalHydration).await;
}

#[tokio::test]
#[ignore = "requires the optimized monitoring and selected Marmot Workers with isolated D1"]
async fn full_image_preserves_the_typed_state_of_a_large_native_invite() {
    scheduled_fixture(Scenario::LargeTypedImages).await;
}

fn fixture_recovery(log: &str, marker: &str) -> Option<Value> {
    let prefix = format!(r#"{{"{marker}":"#);
    log.lines().find_map(|line| {
        let offset = line.find(&prefix)?;
        let value: Value = serde_json::from_str(line[offset..].trim()).unwrap();
        value.get(marker).cloned()
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario { Replay, Ordinary, Welcome, Replacement, Repair, RepeatedRemoval, NativeRing, PublicationFence, Outbound, Repeated, Terminal, Selector, DeferredQuota, DeferredRemoval, FullDeferred, StagedWelcomeSearch, StagedWelcomeTransition, StagedWelcomeAutonomous, MatchingWelcomes, MatchingWelcomesAuto, LargeTypedImages, ContestedWitnesses, DenseCommitGraph, NativeYield, BufferedCustody, FullImages, IncomingProposals, IncomingRemovals, ProposalHydration }

async fn signed_qualification_package(peer: &OfficialRecipient) -> Value {
    use base64::Engine as _;
    use nostr::event::FinalizeEvent;
    let package = peer.fresh_key_package().await.unwrap();
    let event = nostr::prelude::EventBuilder::new(
        Kind::Custom(30443), base64::engine::general_purpose::STANDARD.encode(package.bytes),
    ).finalize(peer.keys()).unwrap();
    serde_json::to_value(event).unwrap()
}

async fn native_removals_by_reference(
    author: &OfficialRecipient,
    group: &cgka_traits::GroupId,
    removed_accounts: &[Vec<u8>],
    self_remove: Option<TransportMessage>,
) -> (Vec<(String, TransportMessage)>, TransportMessage) {
    use cgka_engine::provider::EngineOpenMlsProvider;
    use cgka_traits::group_context::GroupContextSnapshot;
    use cgka_traits::ingest::PeeledContent;
    use cgka_traits::peeler::TransportPeeler;
    use cgka_traits::storage::StorageProvider;
    use cgka_traits::transport::EncryptedPayload;
    use cgka_traits::CgkaEngine;
    use openmls::prelude::{MlsGroup, MlsMessageBodyIn, MlsMessageIn, MlsMessageOut, ProcessedMessageContent};
    use openmls_basic_credential::SignatureKeyPair;
    use openmls_rust_crypto::RustCrypto;
    use openmls_traits::OpenMlsProvider;
    use tls_codec::{Deserialize, Serialize};
    use transport_nostr_peeler::{DEFAULT_EXPORTER_LABEL, NostrMlsPeeler};

    let engine = author.qualification_engine().unwrap();
    let context = GroupContextSnapshot::from_context(engine.group_context(group).unwrap().as_ref(), &[DEFAULT_EXPORTER_LABEL]);
    drop(engine);
    let storage = author.storage();
    let crypto = RustCrypto::default();
    let provider = EngineOpenMlsProvider::<storage_sqlite::SqliteAccountStorage>::new(&crypto, storage.mls_storage());
    let mut group = MlsGroup::load(provider.storage(), &openmls::group::GroupId::from_slice(group.as_slice()))
        .unwrap().unwrap();
    let own_leaf = group.member_at(group.own_leaf_index()).unwrap();
    let signer = SignatureKeyPair::read(provider.storage(), &own_leaf.signature_key,
        group.ciphersuite().signature_algorithm()).unwrap();
    let leaves = group.members().filter_map(|leaf| {
        removed_accounts.iter().any(|account| leaf.credential.serialized_content() == account.as_slice())
            .then_some(leaf.index)
    }).collect::<Vec<_>>();
    assert_eq!(leaves.len(), removed_accounts.len());
    let peeler = NostrMlsPeeler::new();
    let wrap = |message: MlsMessageOut| {
        let ciphertext = message.tls_serialize_detached().unwrap();
        let id = hex::encode(sha2::Sha256::digest(&ciphertext));
        let payload = EncryptedPayload { ciphertext, aad: Vec::new() };
        let context = &context;
        let peeler = &peeler;
        async move { (id, peeler.wrap_group_message(&payload, context).await.unwrap()) }
    };
    let mut proposals = Vec::new();
    if let Some(message) = self_remove {
        let prepared = peeler.prepare_group_message(&message).unwrap();
        let peeled = peeler.peel_group_message(&prepared, &context).await.unwrap();
        let PeeledContent::MlsMessage { bytes } = peeled.content else { panic!("expected a native SelfRemove") };
        let MlsMessageBodyIn::PublicMessage(protocol) = MlsMessageIn::tls_deserialize_exact(&bytes).unwrap().extract()
            else { panic!("expected a public SelfRemove") };
        let processed = group.process_message(&provider, protocol).unwrap();
        let ProcessedMessageContent::ProposalMessage(proposal) = processed.into_content()
            else { panic!("expected an authenticated proposal") };
        group.store_pending_proposal(provider.storage(), *proposal).unwrap();
        proposals.push((hex::encode(sha2::Sha256::digest(&bytes)), message));
    }
    for (index, leaf) in leaves.into_iter().enumerate() {
        if index != 0 && index % 8 == 0 { tokio::time::sleep(Duration::from_millis(1100)).await; }
        let (proposal, _) = group.propose_remove_member(&provider, &signer, leaf).unwrap();
        proposals.push(wrap(proposal).await);
    }
    let (commit, _, _) = group.commit_to_pending_proposals(&provider, &signer).unwrap();
    (proposals, wrap(commit).await.1)
}

async fn scheduled_fixture(scenario: Scenario) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..").canonicalize().unwrap();
    let worker_dir = root.join("crates/watchdog-marmot-worker/worker");
    let wrangler = worker_dir.join("node_modules/.bin/wrangler");
    let scratch = TestDirectory::new();
    let persist = scratch.0.join("state");
    let config = scratch.0.join("watchdog.toml");
    let entry = scratch.0.join("fixture.mjs");
    let relay = start_relay(&worker_dir);
    let _relay_guard = KillProcess(relay.child.id());
    let orders = OfficialRecipient::generate().unwrap();
    let other = OfficialRecipient::generate().unwrap();
    let second = marmot_worker_runtime::Session::generate().unwrap();
    let sender = Keys::generate();
    let other_sender = Keys::generate();

    let production = root.join("crates/watchdog-worker/production.mjs");
    let module = serde_json::to_string(production.to_str().unwrap()).unwrap();
    let pre_summary_worker = (scenario == Scenario::NativeRing)
        .then(|| std::env::var_os("MARMOT_INTEROP_PRE_SUMMARY_BUILD")).flatten().map(PathBuf::from);
    let (legacy_import, sender_class, legacy_flag) = if let Some(baseline) = &pre_summary_worker {
        assert_eq!(fs::read_to_string(baseline.join("source-revision")).unwrap().trim(),
            "8eeba1d8c1c7ab34f51caf1c75ea1e08d0d333e6");
        let shim = baseline.join("worker/shim.mjs").canonicalize().unwrap();
        let path = serde_json::to_string(shim.to_str().unwrap()).unwrap();
        (format!("import {{ MarmotSender as LegacySender }} from {path};"),
            r#"env.FIXTURE_PRE_SUMMARY === "1" ? LegacySender : Sender"#, "1")
    } else { (String::new(), "Sender", "0") };
    fs::write(&entry, format!(r#"
import production, {{ MarmotSender as Sender }} from {module};
{legacy_import}
export class MarmotSender {{
  constructor(state, env) {{
    const SelectedSender = {sender_class};
    this.sender = new SelectedSender(state, env);
    this.storage = state.storage;
    this.dropRecoveryResponse = env.DROP_RECOVERY_RESPONSE === "1";
    this.dropSettlementResponse = env.DROP_RECOVERY_RESPONSE === "2";
    this.dropRepairResponse = env.DROP_REPAIR_RESPONSE === "1";
    this.dropReleaseResponse = env.DROP_REPAIR_RESPONSE === "1";
    this.selectorEpoch = Number(env.FIXTURE_SELECTOR_EPOCH || 0);
    this.dropTerminalResponse = env.DROP_TERMINAL_RESPONSE === "1";
    this.dropSupersessionResponse = env.DROP_SUPERSESSION_RESPONSE === "1";
    this.refuseOutputGroup = env.REFUSE_OUTPUT_GROUP;
    this.dropForegroundPrepare = env.DROP_FOREGROUND_PREPARE === "1";
    this.traceSync = env.FIXTURE_TRACE_SYNC === "1";
  }}
  async fetch(request) {{
    const body = await request.clone().json().catch(() => null);
    if (body?.op === "fixture_arm_convergence_failure" && {qualify_native}) {{
      await this.storage.put("fixture:convergence-failure", "armed");
      return Response.json({{armed:true}});
    }}
    if (body?.op === "recover_replay") {{
      body.message = {{...body.message, qualificationOutputIds:true}};
      if ({verify_native_yield} && await this.storage.get("fixture:native-yield-response") !== "resumed") {{
        body.message.qualificationSingleReplayProbe = true;
      }}
      if ({qualify_native} && await this.storage.get("fixture:convergence-failure") === "prepared") {{
        body.message.qualificationConvergenceFailure = true;
      }}
      if (this.selectorEpoch && body.projectId === "orders") body.message.qualificationSelectorEpoch = this.selectorEpoch;
      if (this.refuseOutputGroup && (await this.storage.get(`fixture:refused-outputs:${{this.refuseOutputGroup}}`) || 0) < 2) {{
        body.message.qualificationOutputFailure = this.refuseOutputGroup;
      }}
      request = new Request(request, {{body:JSON.stringify(body)}});
    }}
    const deferPublication = this.dropForegroundPrepare && body?.op === "deliver" && body?.projectId === "orders"
      && body?.publish === true && !await this.storage.get("fixture:ambiguous-preparation");
    if (deferPublication) {{
      request = new Request(request, {{body:JSON.stringify({{...body, publish:false}})}});
    }}
    const response = await this.sender.fetch(request);
    if (this.traceSync && body?.op === "sync") {{
      const result = await response.clone().json().catch(() => null);
      console.log(JSON.stringify({{fixtureSync: result?.pages?.map(({{stream, hold, ingested, custodyAccepted, caughtUp}}) =>
        ({{stream, hold, ingested, custodyAccepted, caughtUp}})), status:response.status}}));
    }}
    if (deferPublication && response.ok) {{
      const result = await response.clone().json();
      if (result.messageEventId) {{
        await this.storage.put("fixture:ambiguous-preparation", result.messageEventId);
        console.log(JSON.stringify({{fixtureAmbiguousPreparation:result.messageEventId}}));
        return new Response(null, {{status:503}});
      }}
    }}
    if (body?.op === "ingest" && body?.fixtureDropCustodyResponse && response.ok) {{
      return new Response(null, {{status:503}});
    }}
    if (body?.op === "phase3_retained_rehearsal" && body?.fixtureDropRingReply && response.ok) {{
      return new Response(null, {{status:503}});
    }}
    if (body?.operationId === "scheduler-replay-update" && body?.message?.action === "ack" && response.ok) {{
      return new Response(null, {{status:503}});
    }}
    if (body?.fixtureDropStagedReceipt === true && body?.op === "phase2a_receipt" && response.ok) {{
      const result = await response.clone().json();
      if (result.phase === "completion_unknown") return new Response(null, {{status:503}});
    }}
    if (body?.op === "recover_replay" && response.ok) {{
      const result = await response.clone().json();
      if (result.recovery?.imageRestored) console.log("fixtureImageAuthoritySwitched");
      if (body.fixtureDropImageReply && result.recovery?.imageStep) {{
        return new Response(null, {{status:503}});
      }}
      if (result.recovery?.qualificationOutputIds) {{
        console.log(JSON.stringify({{fixtureOutput:result.recovery.qualificationOutputIds}}));
      }}
      if (result.recovery?.qualificationCustodyReason) {{
        console.log(JSON.stringify({{fixtureCustodyReason:result.recovery.qualificationCustodyReason}}));
      }}
      if (result.recovery?.qualificationRefusal) {{
        console.log(JSON.stringify({{fixtureReplayRefusal:result.recovery.qualificationRefusal}}));
      }}
      if (result.recovery?.qualificationNativeReplayProbes) {{
        console.log(JSON.stringify({{fixtureNativeYield:result.recovery}}));
        if ({verify_native_yield}) {{
          const stage = await this.storage.get("fixture:native-yield-response");
          if (!stage) {{
            await this.storage.put("fixture:native-yield-response", "interrupted");
            return new Response(null, {{status:503}});
          }}
          if (stage === "interrupted" && result.recovery.qualificationNativeReplayProbes > 1) {{
            await this.storage.put("fixture:native-yield-response", "resumed");
          }}
        }}
      }}
      if ({qualify_native}) {{
        const phase = await this.storage.get("fixture:convergence-failure");
        if (phase === "armed" && result.recovery?.convergenceSeed === true
            && result.recovery.checkpointBytes > {minimum_seed_bytes}) {{
          await this.storage.put("fixture:convergence-failure", "prepared");
          console.log(JSON.stringify({{fixtureConvergenceSeed:result.recovery}}));
          return new Response(null, {{status:503}});
        }}
        if (phase === "prepared" && result.recovery?.qualificationConvergenceRolledBack) {{
          await this.storage.put("fixture:convergence-failure", "rolled_back");
          console.log("fixtureConvergenceRolledBack");
        }}
        if (phase === "rolled_back" && result.recovery?.qualificationConvergenceApplied) {{
          console.log(JSON.stringify({{fixtureConvergenceApplied:result.recovery}}));
          if ({qualify_proposal_cutover}) {{
            await this.storage.put("fixture:convergence-failure", "applied");
            return new Response(null, {{status:503}});
          }}
        }}
      }}
      if (result.recovery?.qualificationOutputRolledBack) {{
        const failures = (await this.storage.get(`fixture:refused-outputs:${{this.refuseOutputGroup}}`) || 0) + 1;
        await this.storage.put(`fixture:refused-outputs:${{this.refuseOutputGroup}}`, failures);
      }}
      if (this.selectorEpoch && result.recovery?.state === "selector_pending") {{
        console.log(JSON.stringify({{fixtureProofThrough:result.recovery.examinedThrough, selectorNodes:result.recovery.selectorNodes}}));
        const losses = (await this.storage.get("fixture:selector-reply-losses")) || 0;
        if (losses < 2) {{
          await this.storage.put("fixture:selector-reply-losses", losses + 1);
          return new Response(null, {{status:503}});
        }}
      }}
      const fault = this.dropRecoveryResponse && result.recovery?.batches === 1 ? "replay"
        : this.dropSettlementResponse && result.recovery?.settled > 0 ? "output"
        : this.dropReleaseResponse && result.recovery?.releasedInput === true ? "release"
        : this.dropRepairResponse && result.recovery?.repair === true ? "repair"
        : this.dropTerminalResponse && result.recovery?.terminalDrain === true ? "terminal"
        : this.dropSupersessionResponse && result.recovery?.terminalDrain === false ? "supersession" : null;
      if (fault) {{
        this.dropRecoveryResponse = false;
        this.dropSettlementResponse = false;
        this.dropRepairResponse = false;
        // A normal-cadence run lets Workerd evict the DO between ticks.
        // Keep fault injection one-shot for this synthetic account.
        const key = `fixture:drop-response:${{fault}}`;
        if (!await this.storage.get(key)) {{
          await this.storage.put(key, true);
          return new Response(null, {{status:503}});
        }}
      }}
    }}
    return response;
  }}
}}
export default {{
  scheduled: production.scheduled,
  fetch(request, env, ctx) {{
    const url = new URL(request.url);
    if (url.pathname === "/marmot" && url.hostname === "127.0.0.1") {{
      return env.MARMOT_SENDER.get(env.MARMOT_SENDER.idFromName(url.searchParams.get("sender"))).fetch(request);
    }}
    return production.fetch(request, env, ctx);
  }}
}};
"#, verify_native_yield = scenario == Scenario::NativeYield,
        qualify_native = scenario == Scenario::IncomingRemovals
            && matches!(std::env::var("MARMOT_INTEROP_REFERENCE_REMOVALS").as_deref(), Ok("65" | "126" | "129")),
        qualify_proposal_cutover = std::env::var("MARMOT_INTEROP_REFERENCE_REMOVALS").as_deref() == Ok("129"),
        minimum_seed_bytes = if matches!(std::env::var("MARMOT_INTEROP_REFERENCE_REMOVALS").as_deref(), Ok("126" | "129")) {
            12 * 1024
        } else {
            0
        },
    )).unwrap();
    let mut catalog: Value = serde_json::from_str(include_str!("../../../../../examples/orders/catalog.json")).unwrap();
    catalog["monitors"][0]["http"]["path"] = json!("/healthcheck");
    catalog["monitors"][0]["http"]["predicates"][0]["equals"] = json!("ok");
    catalog["projects"].as_array_mut().unwrap().push(json!({
        "id":"nostrmash", "name":"NostrMash", "senderSecret":"NOSTRMASH_BOT_NSEC"
    }));
    let config_text = format!(r#"
name = "watchdog-scheduled-replay"
main = "{entry}"
compatibility_date = "2026-11-22"
compatibility_flags = ["nodejs_compat", "disallow_importable_env"]
[[d1_databases]]
binding = "DB"
database_name = "watchdog-scheduled-replay"
database_id = "00000000-0000-4000-8000-0000000000ab"
migrations_dir = "{migrations}"
[vars]
ENVIRONMENT = "test"
WATCHDOG_CATALOG = '{catalog}'
WATCHDOG_ENABLED = "true"
ALERTS_ENABLED = "true"
ENABLE_MARMOT = "true"
PRIVATE_NETWORK_PROFILE = "true"
ENABLE_ORDERS_API = "true"
ORDERS_READY_URL = "{fixture}/healthcheck"
CHECK_TIMEOUT_MS = "5000"
MARMOT_ALLOW_LOOPBACK = "1"
MARMOT_BOOTSTRAP_RELAYS = "{relay}"
DROP_RECOVERY_RESPONSE = "1"
FIXTURE_TRACE_SYNC = "{trace_sync}"
FIXTURE_PRE_SUMMARY = "{legacy_flag}"
[[durable_objects.bindings]]
name = "MARMOT_SENDER"
class_name = "MarmotSender"
[[migrations]]
tag = "test-v1"
new_sqlite_classes = ["MarmotSender"]
"#, entry = entry.display(), migrations = root.join("migrations").display(), fixture = relay.http, relay = relay.url,
        trace_sync = usize::from(std::env::var("MARMOT_INTEROP_TRACE_SYNC").as_deref() == Ok("1")));
    let retention_run = if scenario == Scenario::Ordinary {
        match std::env::var("MARMOT_INTEROP_RETENTION_RUN").as_deref() {
            Ok("on") => Some(true),
            Ok("off") => Some(false),
            Err(_) => None,
            _ => panic!("retention run must be on or off"),
        }
    } else {
        None
    };
    let config_text = if retention_run == Some(true) {
        config_text.replace("[vars]", "[vars]\nMARMOT_COMPACT_SETTLED_CHAT_PROJECTS = \"orders\"")
    } else {
        config_text
    };
    let config_text = if matches!(scenario, Scenario::Ordinary | Scenario::Outbound) {
        config_text.replace("DROP_RECOVERY_RESPONSE = \"1\"", "DROP_RECOVERY_RESPONSE = \"1\"\nDROP_FOREGROUND_PREPARE = \"1\"")
    } else if matches!(scenario, Scenario::Repair | Scenario::RepeatedRemoval) {
        config_text.replace("DROP_RECOVERY_RESPONSE = \"1\"", "DROP_RECOVERY_RESPONSE = \"1\"\nDROP_REPAIR_RESPONSE = \"1\"")
    } else if scenario == Scenario::DeferredRemoval {
        config_text.replace("DROP_RECOVERY_RESPONSE = \"1\"", "DROP_RECOVERY_RESPONSE = \"1\"\nDROP_SUPERSESSION_RESPONSE = \"1\"")
    } else { config_text };
    fs::write(&config, &config_text).unwrap();
    let recipients = json!({"orders":orders.public_key_hex(),"nostrmash":other.public_key_hex()});
    fs::write(scratch.0.join(".dev.vars"), format!(
        "OPERATOR_TOKEN={TOKEN}\nMARMOT_OPERATOR_TOKEN={TOKEN}\nMARMOT_STORAGE_KEY={}\nORDERS_BOT_NSEC={}\nNOSTRMASH_BOT_NSEC={}\nPROJECT_RECIPIENTS='{recipients}'\n",
        Keys::generate().secret_key().to_secret_hex(),
        sender.secret_key().to_bech32().unwrap(),
        other_sender.secret_key().to_bech32().unwrap(),
    )).unwrap();
    let config_path = config.to_str().unwrap();
    let state = persist.to_str().unwrap();
    let d1 = |action: &[&str]| {
        let output = Command::new(&wrangler)
            .arg("d1").args(action).args(["--local","--persist-to",state,"--config",config_path])
            .output().unwrap();
        assert!(output.status.success(), "D1: {}", String::from_utf8_lossy(&output.stderr));
        output.stdout
    };
    d1(&["migrations","apply","watchdog-scheduled-replay"]);
    let query = |sql: &str| {
        let result = d1(&["execute","watchdog-scheduled-replay","--json","--command",sql]);
        serde_json::from_slice::<Value>(&result).unwrap()[0]["results"].clone()
    };
    let _standalone = choose_standalone_port();
    let port = standalone_port();
    let endpoint = format!("http://127.0.0.1:{port}");
    let mut worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
    let tick = || worker_json(&format!("{endpoint}/__scheduled?cron=*+*+*+*+*"), None);
    let post_status = |body: Value| post_raw(port, "orders", &serde_json::to_vec(&body).unwrap(), true);
    let post = |body: Value| {
        let (status, response) = post_status(body.clone());
        assert_eq!(status, 200, "{} {}: {response}", body["op"], body["message"]["action"]);
        serde_json::from_str::<Value>(&response).unwrap()
    };
    let onboarding = format!("{endpoint}/v1/diagnostics/marmot/onboard");
    for project in ["orders", "nostrmash"] {
        let onboarded = worker_json(&onboarding, Some(&json!({"projectId":project,"operationId":format!("replay-{project}")})));
        assert_eq!(onboarded["connected"], true, "{onboarded}");
    }
    let migrate_orders = || {
        let migrate = |step| post(json!({"op":"phase2a_migration","text":step}));
        let readiness = post(json!({"op":"readiness"}));
        if readiness["storageFormat"] != "granular_publications_v5_outcomes" {
            // Compare the standard admission refusal with an isolated budget
            // for the measured live image, retained image, restore copy and
            // unchanged settlement reserve. Keep the default diagnostic.
            let budget = if scenario == Scenario::LargeTypedImages
                && std::env::var("MARMOT_INTEROP_IMAGE_CAPACITY_COMPARISON").as_deref() == Ok("1")
            { 32_000_000 } else { 27_500_000 };
            assert_eq!(migrate("stage")["staged"], true);
            assert!((0..96).any(|_| migrate("validate_history")["historyReady"] == true));
            assert_eq!(migrate("promote")["format"], "granular");
            assert!((0..96).any(|_| post(json!({"op":"phase2a_history","text":"stage"}))["ready"] == true));
            assert_eq!(post(json!({"op":"phase2a_history","text":"promote","message":{
                "segmentedAttempts":true,"indexedAttempts":true,"indexedOutcomes":true,"admissionBudgetBytes":budget
            }}))["active"], true);
        }
    };
    let import_orders = || {
        let source = post(json!({"op":"phase3_retained_rehearsal","message":{"action":"preflight"}}));
        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","message":{
            "action":"import","sourceRevision":source["sourceRevision"],"sourceGeneration":source["sourceGeneration"]
        }}))["imported"], true);
    };
    if scenario == Scenario::Outbound {
        migrate_orders();
        import_orders();
    }
    publish_key_package(&worker_dir, &relay.url, &scratch.0, &orders).await;
    publish_key_package(&worker_dir, &relay.url, &scratch.0, &other).await;
    let prepared_welcome = if scenario == Scenario::Outbound {
        let established = post(json!({"op":"establish","operationId":"outbound-restart-welcome","fault":"before_welcome_publish"}));
        assert_eq!(established["groupBound"], true, "{established}");
        assert!(query_relay(&worker_dir, &relay.url, &json!({"kinds":[1059],"#p":[orders.public_key_hex()]})).is_empty());
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        let retry = post(json!({"op":"establish","operationId":"outbound-restart-welcome"}));
        assert_eq!(established["welcomes"], retry["welcomes"]);
        assert_eq!(retry["messagePhase"], "relay_accepted", "{retry}");
        Some((established["groupIdHex"].clone(), established["welcomes"][0].clone()))
    } else { None };
    tick();
    let welcome = |peer: &OfficialRecipient| {
        let events = query_relay(&worker_dir, &relay.url, &json!({"kinds":[1059],"#p":[peer.public_key_hex()]}));
        assert_eq!(events.len(), 1);
        retrieved_transport(events[0].clone())
    };
    let group_id = orders.join_welcome(welcome(&orders)).await.unwrap();
    let group = hex::encode(group_id.as_slice());
    let other_group = other.join_welcome(welcome(&other)).await.unwrap();

    if let Some((expected_group, expected_welcome)) = prepared_welcome {
        assert_eq!(expected_group, group);
        assert_eq!(serde_json::to_value(welcome(&orders)).unwrap(), expected_welcome);
        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"fixture_unbind"}}))["unbound"], true);
        let rebound = post(json!({"op":"establish","operationId":"reuse-installed-conversation"}));
        assert_eq!(rebound["groupIdHex"], group, "{rebound}");
        assert_eq!(rebound["messagePhase"], "relay_accepted", "{rebound}");
        assert!(rebound["welcomes"].is_null(), "{rebound}");
        assert_eq!(query_relay(&worker_dir, &relay.url, &json!({"kinds":[1059],"#p":[orders.public_key_hex()]})).len(), 1);
        println!("phase3_mwil_new_outbound {}", json!({"restartedBeforePublish":true,
            "exactWelcome":true,"nativeJoin":true,"reusedInstalledConversation":true}));
    } else {
        migrate_orders();
    }
    // Join the second peer's conversation using the existing Watchdog KeyPackage.
    let account_package = post(json!({"op":"key_package"}));
    let account_identity = account_package["pubkey"].as_str().unwrap();
    let package = marmot_worker_runtime::Session::key_package_from_relay_event(
        &account_package["event"], account_identity,
    ).unwrap();
    second.configure("replay-second-peer", account_identity, std::slice::from_ref(&relay.url), false).unwrap();
    let (second_group_id, mut welcomes) = second.create_group(
        "replay-second-welcome", "second replay conversation", vec![package], vec![relay.url.clone()],
    ).await.unwrap();
    let second_group = hex::encode(second_group_id.as_slice());
    assert_ne!(second_group, group);
    let welcome = welcomes.remove(0);
    if scenario == Scenario::Outbound {
        assert_eq!(post(json!({"op":"ingest","message":welcome}))["custody"], "retained");
        query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        tick();
    } else if !matches!(scenario, Scenario::Welcome | Scenario::Replacement | Scenario::Repair | Scenario::RepeatedRemoval | Scenario::NativeRing | Scenario::PublicationFence) {
        assert_eq!(post(json!({"op":"join_welcome","welcome":welcome}))["joined"], true);
    }
    if scenario != Scenario::Outbound {
        import_orders();
    }
    if matches!(scenario, Scenario::Welcome | Scenario::Replacement | Scenario::Repair | Scenario::RepeatedRemoval | Scenario::NativeRing | Scenario::PublicationFence) {
        let update = post(json!({"op":"self_update","groupIdHex":group,"operationId":"welcome-overlapping-update"}));
        let buffered = orders.send_chat(&group_id, "primary history during account ingress").await.unwrap();
        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"ingest","transport":buffered,"deferProjection":true,"verifyReplayInput":true}}))["retainedRaw"], true);
        assert_eq!(post(json!({"op":"phase2a_receipt","operationId":"welcome-overlapping-update","message":{
            "role":"message","outcome":"relay_accepted","eventId":update["messageEventId"],
            "attemptId":"welcome-overlapping-update","relay":relay.url
        }}))["phase"], "relay_accepted");
        if matches!(scenario, Scenario::NativeRing | Scenario::RepeatedRemoval) {
            orders.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
            orders.settle(&group_id).await.unwrap();
        }
        let pending = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"inspect"}}));
        assert_eq!(pending["replay"]["after"], 0);

        let signed = marmot_worker_runtime::Session::transport_json(&welcome).unwrap();
        let welcome_id = signed["id"].clone();
        publish_value(&worker_dir, &relay.url, &scratch.0, &signed);
        let sync = post(json!({"op":"sync","message":{"relayOnly":true}}));
        let inbox = sync["pages"].as_array().unwrap().iter().find(|page| page["stream"] == "inbox-1059").unwrap();
        assert_eq!(inbox["custodyAccepted"], 1, "{sync}");
        assert_eq!(inbox["caughtUp"], true, "{inbox}");
        worker_json(&format!("{}/control", relay.http), Some(&json!({"forgetIds":[welcome_id]})));
        assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[welcome_id]})).is_empty());

        stop_child(&mut worker.0);
        fs::write(&config, config_text.replace("DROP_RECOVERY_RESPONSE = \"1\"", "DROP_RECOVERY_RESPONSE = \"0\"")).unwrap();
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        tick();
        let joined = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"inspect","transportId":welcome_id}}));
        assert_eq!(joined["epoch"], second.epoch(&second_group_id).unwrap(), "{joined}");
        assert!(!joined["snapshots"].as_array().unwrap().is_empty(), "{joined}");
        publish_value(&worker_dir, &relay.url, &scratch.0, &signed);
        let duplicate = post(json!({"op":"sync","message":{"relayOnly":true}}));
        let inbox_duplicate = duplicate["pages"].as_array().unwrap().iter().find(|page| page["stream"] == "inbox-1059").unwrap();
        assert_eq!(inbox_duplicate["custodyAccepted"], 0, "{duplicate}");
        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"inspect"}}))["epoch"], joined["epoch"]);
        let follow_up = second.send_chat("joined-route-follow-up", &second_group_id,
            "ordinary sync after an account-wide Welcome").await.unwrap();
        let follow_up_id = marmot_worker_runtime::Session::message_id_hex(&follow_up);
        publish_value(&worker_dir, &relay.url, &scratch.0,
            &marmot_worker_runtime::Session::transport_json(&follow_up).unwrap());
        query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        tick();
        let after_sync = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"inspect","transportId":follow_up_id}}));
        assert_eq!(after_sync["processedTransport"], true, "{after_sync}");
        assert!(after_sync["syncCursors"].as_array().unwrap().iter().any(|cursor| {
            cursor["stream"].as_str().is_some_and(|stream| stream.starts_with(&format!("joined:{second_group}:445:")))
                && cursor["caught_up"] == true
        }), "{after_sync}");
        if matches!(scenario, Scenario::Replacement | Scenario::Repair | Scenario::RepeatedRemoval | Scenario::NativeRing | Scenario::PublicationFence) {
            use cgka_traits::{MemberId, SendIntent};

            let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
            let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":"inspect"}}));
            let offers = || post(json!({"op":"pending_rejoins","groupIdHex":second_group}))["offers"].clone();
            let publish = |transport: &TransportMessage| publish_value(&worker_dir, &relay.url, &scratch.0,
                &marmot_worker_runtime::Session::transport_json(transport).unwrap());

            second.qualification_evolve_membership(SendIntent::RemoveMembers {
                group_id: second_group_id.clone(),
                members: vec![MemberId::new(hex::decode(account_identity).unwrap())],
            }).await.unwrap();
            let package_event = post(json!({"op":"key_package"}));
            let package = marmot_worker_runtime::Session::key_package_from_relay_event(
                &package_event["event"], account_identity,
            ).unwrap();
            let (_, mut welcomes) = second.qualification_evolve_membership(SendIntent::Invite {
                group_id: second_group_id.clone(), key_packages: vec![package], initial_admins: Vec::new(),
            }).await.unwrap();
            let replacement = welcomes.pop().unwrap();
            assert_eq!(second.epoch(&second_group_id).unwrap(), 3);

            // The alternate copy advances locally without publishing to the
            // owner's branch. Its retained updates are genuine signed commits.
            for index in 1..=4 {
                let operation = format!("replacement-local-branch-{index}");
                let update = post(json!({"op":"self_update","groupIdHex":second_group,"operationId":operation}));
                let receipt = post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
                    "role":"message","outcome":"relay_accepted","eventId":update["messageEventId"],
                    "attemptId":operation,"relay":relay.url
                }}));
                assert_eq!(receipt["phase"], "relay_accepted", "{receipt}");
                due();
                tick();
            }
            assert_eq!(inspect()["epoch"], 5);
            let verify_prior_image = scenario == Scenario::Replacement
                && std::env::var("MARMOT_INTEROP_REPLACEMENT_IMAGE_FENCE").as_deref() == Ok("1");
            let original_image = |action, partitioned| json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":action,"image":if partitioned {"watchdog-full-original-installation"} else {"inline-original-installation"},"partitioned":partitioned}});
            if verify_prior_image {
                assert_eq!(post(original_image("capture_full", false))["captured"], true);
                assert_eq!(post(original_image("capture_full", true))["capturePending"], true);
                due();
                tick();
                assert!(inspect()["snapshots"].as_array().unwrap().iter().any(|entry| entry == "watchdog-full-original-installation"));
            }
            publish(&replacement);
            // Exercise consent after a durable direct handoff. The ordinary
            // D1 scheduler owns work after that handoff.
            assert_eq!(post(json!({"op":"ingest","message":replacement}))["custody"], "retained");
            due();
            tick();
            let offer = offers().as_array().and_then(|values| values.first()).cloned()
                .unwrap_or_else(|| panic!("replacement offer did not become available: {}", inspect()));
            assert_eq!(offer["welcomeId"], marmot_worker_runtime::Session::message_id_hex(&replacement));
            assert_eq!(offer["offeredEpoch"], 3);
            let held = inspect();
            assert_eq!(held["epoch"], 5);
            let consent = |token: &Value, fault: Option<&str>| {
                let mut request = json!({"op":"confirm_rejoin","groupIdHex":second_group,
                    "message":{"welcomeId":offer["welcomeId"],"localStateToken":token}});
                if let Some(fault) = fault { request["fault"] = json!(fault); }
                request
            };
            assert_eq!(post_status(consent(&json!("00".repeat(32)), None)).0, 400);
            assert_eq!(post_status(consent(&offer["localStateToken"], Some("before_head"))).0, 400);
            assert_eq!(inspect()["revision"], held["revision"]);
            assert_eq!(offers()[0], offer);
            if scenario == Scenario::PublicationFence {
                let old_operation = "replacement-unsettled-update";
                let prepare = || post(json!({"op":"self_update","operationId":old_operation,"groupIdHex":second_group}));
                let old = prepare();
                let mut uppercase = consent(&offer["localStateToken"], None);
                uppercase["groupIdHex"] = json!(second_group.to_uppercase());
                let (status, error) = post_status(uppercase);
                assert_eq!(status, 400);
                assert!(error.contains("group epoch is unsettled"), "{error}");
                assert_eq!(inspect()["epoch"], 5);
                assert_eq!(prepare()["message"], old["message"]);
                let settled = post(json!({"op":"phase2a_receipt","operationId":old_operation,"message":{
                    "role":"message","outcome":"relay_accepted","eventId":old["messageEventId"],
                    "attemptId":old_operation,"relay":relay.url
                }}));
                assert_eq!(settled["phase"], "relay_accepted", "{settled}");
                due();
                tick();
                assert_eq!(inspect()["epoch"], 6);
                assert_eq!(post_status(consent(&offer["localStateToken"], None)).0, 400);
                let current = offers().as_array().and_then(|values| values.first()).cloned()
                    .expect("settled publication permits current consent");
                assert_eq!(current["welcomeId"], offer["welcomeId"]);
                assert_ne!(current["localStateToken"], offer["localStateToken"]);
                let installed = post(consent(&current["localStateToken"], None));
                assert_eq!(installed["installedEpoch"], 3, "{installed}");
                println!("phase3_replacement_publication_fence {}", json!({"unsettledPreparationFenced":true,
                    "exactRetry":true,"settledBeforeReplacement":true,"staleConsentRejected":true}));
                stop_child(&mut worker.0);
                return;
            }
            let reply = post(consent(&offer["localStateToken"], None));
            assert_eq!(reply["installedEpoch"], 3, "{reply}");
            assert_eq!(inspect()["epoch"], 3);
            assert_eq!(offers(), json!([]));

            stop_child(&mut worker.0);
            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            let (advance, _) = second.qualification_evolve_membership(SendIntent::SelfUpdate {
                group_id: second_group_id.clone(),
            }).await.unwrap();
            publish(&advance);
            for _ in 0..8 {
                due();
                tick();
                if inspect()["epoch"] == 4 { break; }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            let advanced = inspect();
            assert_eq!(advanced["epoch"], 4, "the relay-delivered peer commit did not converge: {advanced}");
            let current = second.send_chat("joined-route-after-replacement", &second_group_id,
                "signed after the installed copy advanced again").await.unwrap();
            publish(&current);
            due();
            tick();
            let current_state = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":"inspect","transportId":marmot_worker_runtime::Session::message_id_hex(&current)}}));
            assert_eq!(current_state["processedTransport"], true, "{current_state}");
            if verify_prior_image {
                due();
                tick();
                let authoritative = inspect();
                assert_eq!(authoritative["epoch"], 4);
                for partitioned in [false, true] {
                    let (code, response) = post_status(original_image("restore_full", partitioned));
                    assert_eq!(code, 400, "partitioned={partitioned}: {response}");
                    // The pinned explicit replacement reducer releases the prior copy's snapshots.
                    assert!(response.contains("not found"), "partitioned={partitioned}: {response}");
                    assert_eq!(inspect()["revision"], authoritative["revision"]);
                }
                println!("phase3_cross_installation_image_fence {}", json!({"before":5,"installed":3,"after":4,
                    "inlineRejected":true,"partitionedRejected":true,"authorityPreserved":true}));
            }
            println!("phase3_live_replacement_consent {}", json!({"before":5,"installed":3,"after":4,
                "staleConsentRejected":true,"rollback":true,"schedulerFollowUp":true}));

            if matches!(scenario, Scenario::Repair | Scenario::RepeatedRemoval | Scenario::NativeRing) {
                let (removal, _) = second.qualification_evolve_membership(SendIntent::RemoveMembers {
                    group_id: second_group_id.clone(),
                    members: vec![MemberId::new(hex::decode(account_identity).unwrap())],
                }).await.unwrap();
                publish(&removal);
                for _ in 0..5 {
                    if inspect()["lifecycle"]["removed"] == true { break; }
                    due();
                    tick();
                    if inspect()["lifecycle"]["removed"] == true { break; }
                    std::thread::sleep(Duration::from_millis(350));
                }
                assert_eq!(inspect()["lifecycle"]["removed"], true, "{}", inspect());
                let package_event = post(json!({"op":"key_package"}));
                let package = marmot_worker_runtime::Session::key_package_from_relay_event(
                    &package_event["event"], account_identity,
                ).unwrap();
                let (_, mut welcomes) = second.qualification_evolve_membership(SendIntent::Invite {
                    group_id: second_group_id.clone(), key_packages: vec![package], initial_admins: Vec::new(),
                }).await.unwrap();
                let replacement = welcomes.pop().unwrap();
                if scenario == Scenario::NativeRing {
                    let arrival = |id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                        "message":{"action":"fixture_message_arrival","id":id}}));
                    let processed = |id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                        "message":{"action":"inspect","transportId":id}}))["processedTransport"] == true;
                    let mut inputs: Vec<(String, Value, TransportMessage)> = Vec::new();
                    let mut expected_outputs = Vec::new();
                    let mut maximum_message_reads = 0;
                    let mut maximum_read_bytes = 0;
                    let mut maximum_written_bytes = 0;
                    for index in 0..if pre_summary_worker.is_some() { 66 } else { 259 } {
                        let operation = format!("native-ring-{index}");
                        let input = second.send_chat(&operation, &second_group_id,
                            &format!("native removed copy input {index}")).await.unwrap();
                        let id = marmot_worker_runtime::Session::message_id_hex(&input);
                        let mut request = json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                            "message":{"action":"ingest","transport":input,"verifyReplayInput":true}});
                        if pre_summary_worker.is_some() && index == 65 {
                            let before = inspect()["revision"].clone();
                            let prefix = post(request.clone());
                            assert_eq!(prefix["selectorPending"], true, "{prefix}");
                            let mut retry = request.clone();
                            retry["message"]["selectorContinuation"] = prefix["selectorContinuation"].clone();
                            let (status, error) = post_status(retry);
                            assert_eq!(status, 400, "{error}");
                            assert!(error.contains("complete MDK selector exceeds its operation envelope"), "{error}");
                            assert_eq!(inspect()["revision"], before);
                            assert!(arrival(&id)["ordinal"].is_null());
                            stop_child(&mut worker.0);
                            fs::write(&config, config_text.replace("FIXTURE_PRE_SUMMARY = \"1\"", "FIXTURE_PRE_SUMMARY = \"0\"")).unwrap();
                            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                            let first = post(request.clone());
                            assert_eq!(first["selectorPending"], true, "{first}");
                            assert!(first["examinedThrough"].is_u64(), "{first}");
                            assert_eq!(inspect()["revision"], before);
                            request["message"]["selectorContinuation"] = first["selectorContinuation"].clone();
                            let continued = post(request);
                            assert_eq!(continued["retainedRaw"], true, "{continued}");
                            for (previous_id, ordinal, _) in &inputs {
                                assert_eq!(arrival(previous_id)["ordinal"], *ordinal);
                            }
                            assert!(arrival(&id)["ordinal"].is_u64());
                            println!("phase3_legacy_removed_ring {}", json!({"baselineRetained":65,
                                "candidateRetained":66,"sameDatabase":true,"selectorNodes":first["selectorNodes"],
                                "examinedThrough":first["examinedThrough"],"olderOrdinalsUnchanged":true}));
                            stop_child(&mut worker.0);
                            return;
                        }
                        if index == 256 {
                            let revision = inspect()["revision"].clone();
                            request["fault"] = json!("before_head");
                            assert_eq!(post_status(request.clone()).0, 400);
                            assert_eq!(inspect()["revision"], revision);
                            assert_eq!(arrival(&inputs[0].0)["ordinal"], inputs[0].1);
                            request["fault"] = Value::Null;
                            request["fixtureDropRingReply"] = json!(true);
                            assert_eq!(post_status(request).0, 503);
                            stop_child(&mut worker.0);
                            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                            assert_eq!(post(json!({"op":"ingest","message":inputs[0].2}))["custody"], "retained");
                        } else {
                            let retained = post(request);
                            assert_eq!(retained["retainedRaw"], true, "input {}: {retained}", index + 1);
                            maximum_message_reads = maximum_message_reads.max(retained["trace"]["selectedMessageReads"].as_u64().unwrap());
                            maximum_read_bytes = maximum_read_bytes.max(retained["trace"]["payloadRead"].as_u64().unwrap());
                            maximum_written_bytes = maximum_written_bytes.max(retained["trace"]["payloadWritten"].as_u64().unwrap());
                        }
                        let position = arrival(&id)["ordinal"].clone();
                        assert!(position.is_u64(), "input {} has no native owner", index + 1);
                        expected_outputs.push(native_output_id(second.storage(), &input));
                        inputs.push((id.clone(), position, input));
                        if index >= 256 {
                            let (old_id, old_ordinal, _) = &inputs[index - 256];
                            let old = arrival(old_id);
                            assert_eq!(old["custodyOrdinal"], *old_ordinal, "{old}");
                            assert!(old["ordinal"].is_null(), "{old}");
                        }
                        second.note_message_outcome(&operation, "relay_accepted", &id, &relay.url,
                            &operation, "").await.unwrap();
                        second.storage().expire_operation_push(&operation, marmot_worker_runtime::clock::unix_ms()).unwrap();
                    }
                    assert!(maximum_message_reads < 16, "removed-ring query opened {maximum_message_reads} bodies");
                    due();
                    tick();
                    for (id, ordinal, _) in &inputs[..3] {
                        let old = arrival(id);
                        assert_eq!(old["custodyOrdinal"], *ordinal, "{old}");
                        assert!(old["ordinal"].is_null(), "release cycled into the same ring: {old}");
                    }
                    let independent = orders.send_chat(&group_id, "independent ingress while release waits for Welcome").await.unwrap();
                    let independent_id = marmot_worker_runtime::Session::message_id_hex(&independent);
                    publish(&independent);
                    due();
                    tick();
                    assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                        "message":{"action":"inspect","transportId":independent_id}}))["processedTransport"], true);
                    let welcome_id = marmot_worker_runtime::Session::message_id_hex(&replacement);
                    assert_eq!(post(json!({"op":"ingest","message":replacement}))["custody"], "retained");
                    assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[welcome_id,inputs[0].0]})).is_empty());
                    stop_child(&mut worker.0);
                    worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                    let recovery_started = Instant::now();
                    let repeat_removal = std::env::var("MARMOT_INTEROP_RING_REPEAT_REMOVAL").as_deref() == Ok("1");
                    let mut queued_removal = None;
                    let mut recovery_log = String::new();
                    let mut cycles = 0;
                    for _ in 0..12 {
                        due();
                        tick();
                        cycles += 1;
                        let progress = inspect();
                        if let Some((removed_epoch, _, _)) = &queued_removal {
                            if progress["lifecycle"]["removed"] == true && progress["epoch"] == *removed_epoch {
                                break;
                            }
                            continue;
                        }
                        if repeat_removal && progress["lifecycle"]["removed"] == false {
                            let pending = inputs.iter().filter(|(id, _, _)| !processed(id)).count();
                            assert!(pending > 0, "genuine ring replay drained before the second removal: {progress}");
                            let installed_epoch = progress["epoch"].clone();
                            let (second_removal, _) = second.qualification_evolve_membership(SendIntent::RemoveMembers {
                                group_id: second_group_id.clone(),
                                members: vec![MemberId::new(hex::decode(account_identity).unwrap())],
                            }).await.unwrap();
                            let removal_id = marmot_worker_runtime::Session::message_id_hex(&second_removal);
                            assert_eq!(post(json!({"op":"ingest","message":second_removal}))["custody"], "retained");
                            assert_eq!(inspect()["epoch"], installed_epoch);
                            assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[removal_id]})).is_empty());
                            let independent = orders.send_chat(&group_id, "independent during genuine ring replay").await.unwrap();
                            assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                                "message":{"action":"ingest","transport":independent}}))["chats"],
                                json!(["independent during genuine ring replay"]));
                            queued_removal = Some((second.epoch(&second_group_id).unwrap(), removal_id, pending));
                            stop_child(&mut worker.0);
                            // The Workerd launcher truncates its log on reopen.
                            // Keep earlier confirmed outputs in the ordering proof.
                            recovery_log = fs::read_to_string(scratch.0.join("watchdog-wrangler.log")).unwrap();
                            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                            continue;
                        }
                        if progress["lifecycle"]["removed"] == false && progress["lifecycle"]["custody"] == false
                            && progress["replay"].is_null()
                            && post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                                "message":{"action":"output_page"}}))["events"] == json!([])
                        {
                            break;
                        }
                    }
                    let installed = inspect();
                    assert_eq!(queued_removal.is_some(), repeat_removal);
                    assert_eq!(installed["lifecycle"]["removed"], repeat_removal, "{installed}");
                    assert_eq!(installed["epoch"], second.epoch(&second_group_id).unwrap(), "{installed}");
                    assert_eq!(installed["lifecycle"]["custody"], false, "{installed}");
                    for (id, ordinal, _) in &inputs {
                        assert!(processed(id), "signed ring input has no completed canonical disposition");
                        let final_row = arrival(id);
                        assert!(final_row["custodyOrdinal"].is_null(), "{final_row}");
                        if !final_row["state"].is_null() {
                            assert_eq!(final_row["ordinal"], *ordinal, "{final_row}");
                            assert_eq!(final_row["state"], "Processed", "{final_row}");
                        }
                    }
                    recovery_log.push_str(&fs::read_to_string(scratch.0.join("watchdog-wrangler.log")).unwrap());
                    let settled = recovery_log.lines().filter_map(|line| {
                        let (_, json) = line.split_once("{\"fixtureOutput\":")?;
                        let row: Value = serde_json::from_str(json.strip_suffix('}')?).ok()?;
                        (row["group"] == second_group).then(|| row["ids"].as_array().unwrap().clone())
                    }).flatten().filter_map(|value| value.as_str().map(str::to_owned))
                        .filter(|id| expected_outputs.contains(id)).collect::<Vec<_>>();
                    assert_eq!(settled.len(), expected_outputs.len(), "native application outputs were missing or duplicated");
                    assert!(settled.iter().eq(&expected_outputs), "native application outputs changed arrival order");
                    if let Some((removed_epoch, removal_id, pending)) = queued_removal {
                        assert!(processed(&removal_id));
                        let package_event = post(json!({"op":"key_package"}));
                        let package = marmot_worker_runtime::Session::key_package_from_relay_event(
                            &package_event["event"], account_identity,
                        ).unwrap();
                        let (_, mut welcomes) = second.qualification_evolve_membership(SendIntent::Invite {
                            group_id: second_group_id.clone(), key_packages: vec![package], initial_admins: Vec::new(),
                        }).await.unwrap();
                        let welcome = welcomes.pop().unwrap();
                        assert_eq!(post(json!({"op":"ingest","message":welcome}))["custody"], "retained");
                        let reopened_epoch = second.epoch(&second_group_id).unwrap();
                        for _ in 0..12 {
                            due();
                            tick();
                            let state = inspect();
                            if state["epoch"] == reopened_epoch && state["lifecycle"]["removed"] == false { break; }
                        }
                        assert_eq!(inspect()["epoch"], reopened_epoch);
                        assert_eq!(inspect()["lifecycle"]["removed"], false);
                        println!("phase3_genuine_ring_repeat_removal {}", json!({"remainingAtSecondRemoval":pending,
                            "removedEpoch":removed_epoch,"reopenedEpoch":reopened_epoch,"relayCopy":false,"restart":true}));
                    }
                    let fresh = second.send_chat("after-native-ring", &second_group_id, "peer progress after native ring").await.unwrap();
                    let id = marmot_worker_runtime::Session::message_id_hex(&fresh);
                    publish(&fresh);
                    due();
                    tick();
                    assert!(processed(&id));
                    println!("phase3_native_removed_ring_completed {}", json!({"signedInputs":inputs.len(),
                        "maximumMessageReads":maximum_message_reads,"cycles":cycles,"evictedAfterSaturation":3,
                        "maximumReadBytes":maximum_read_bytes,"maximumWrittenBytes":maximum_written_bytes,
                        "recoveryElapsedMs":recovery_started.elapsed().as_millis(),"databaseBytes":installed["databaseBytes"],
                        "oldestOrdinalPreserved":true,"independentIngress":true,"exactApplicationOutputs":settled.len()}));
                    stop_child(&mut worker.0);
                    return;
                }
                let mut expected = Vec::new();
                let mut exact_inputs = Vec::new();
                const ROWS: usize = 66;
                for index in 0..ROWS {
                    let input = second.send_chat(&format!("repair-{index}"), &second_group_id,
                        &format!("input accepted by the removed copy {index}")).await.unwrap();
                    expected.push(marmot_worker_runtime::Session::message_id_hex(&input));
                    if scenario == Scenario::RepeatedRemoval {
                        exact_inputs.push(input.clone());
                    }
                    let retained = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                        "message":{"action":"ingest","transport":input,"verifyReplayInput":true,"fixtureLegacyRefusal":true}}));
                    assert_eq!(retained["retainedRaw"], true);
                }
                let arrival = |id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                    "message":{"action":"fixture_message_arrival","id":id}}));
                let oldest = expected[..2].iter().map(|id| {
                    assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[id]})).is_empty());
                    (id, arrival(id)["ordinal"].as_u64().unwrap())
                }).collect::<Vec<_>>();
                assert_eq!(post(json!({"op":"ingest","message":replacement}))["custody"], "retained");
                due();
                tick();
                let started = inspect();
                assert_eq!(started["epoch"], second.epoch(&second_group_id).unwrap(), "{started}");
                assert_eq!(started["lifecycle"]["removed"], false, "{started}");
                let remaining = started["lifecycle"]["refusedRepair"]["remaining"].as_u64().unwrap_or(0);
                assert!((1..64).contains(&remaining), "repair did not checkpoint before the lost reply: {started}");
                if scenario == Scenario::RepeatedRemoval {
                    let recorded = expected.iter().map(|id| arrival(id)["ordinal"].clone()).collect::<Vec<_>>();
                    let identity = MemberId::new(hex::decode(account_identity).unwrap());
                    let (removal, _) = second.qualification_evolve_membership(SendIntent::RemoveMembers {
                        group_id: second_group_id.clone(), members: vec![identity],
                    }).await.unwrap();
                    let removed_epoch = second.epoch(&second_group_id).unwrap();
                    let removal_id = marmot_worker_runtime::Session::message_id_hex(&removal);
                    assert_eq!(post(json!({"op":"ingest","message":removal}))["custody"], "retained");
                    assert_eq!(inspect()["lifecycle"]["refusedRepair"], started["lifecycle"]["refusedRepair"]);
                    assert_eq!(inspect()["lifecycle"]["removed"], false);
                    assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[removal_id]})).is_empty());
                    let independent = orders.send_chat(&group_id, "independent during the second removal custody").await.unwrap();
                    assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                        "message":{"action":"ingest","transport":independent}}))["chats"],
                        json!(["independent during the second removal custody"]));
                    stop_child(&mut worker.0);
                    worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                    for _ in 0..12 {
                        due();
                        tick();
                        let state = inspect();
                        if state["epoch"] == removed_epoch && state["lifecycle"]["removed"] == true { break; }
                    }
                    assert_eq!(inspect()["epoch"], removed_epoch);
                    assert_eq!(inspect()["lifecycle"]["removed"], true);

                    let package_event = post(json!({"op":"key_package"}));
                    let package = marmot_worker_runtime::Session::key_package_from_relay_event(
                        &package_event["event"], account_identity,
                    ).unwrap();
                    let (_, mut welcomes) = second.qualification_evolve_membership(SendIntent::Invite {
                        group_id: second_group_id.clone(), key_packages: vec![package], initial_admins: Vec::new(),
                    }).await.unwrap();
                    let welcome = welcomes.pop().unwrap();
                    let welcome_id = marmot_worker_runtime::Session::message_id_hex(&welcome);
                    let reopened_epoch = second.epoch(&second_group_id).unwrap();
                    assert_eq!(post(json!({"op":"ingest","message":welcome}))["custody"], "retained");
                    for _ in 0..12 {
                        due();
                        tick();
                        if let Some(offer) = offers().as_array().and_then(|offers| offers.iter().find(|offer| offer["welcomeId"] == welcome_id)) {
                            let accepted = post(json!({"op":"confirm_rejoin","groupIdHex":second_group,
                                "message":{"welcomeId":welcome_id,"localStateToken":offer["localStateToken"]}}));
                            assert_eq!(accepted["installedEpoch"], reopened_epoch);
                        }
                        let state = inspect();
                        if state["epoch"] == reopened_epoch && state["lifecycle"]["custody"] == false
                            && state["lifecycle"]["refusedRepair"].is_null() { break; }
                    }
                    let reopened = inspect();
                    assert_eq!(reopened["epoch"], reopened_epoch, "{reopened}");
                    assert_eq!(reopened["lifecycle"]["removed"], false, "{reopened}");
                    assert_eq!(reopened["lifecycle"]["custody"], false, "{reopened}");
                    assert!(reopened["lifecycle"]["refusedRepair"].is_null(), "{reopened}");
                    for ((id, ordinal), transport) in expected.iter().zip(&recorded).zip(&exact_inputs) {
                        let row = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                            "message":{"action":"fixture_message_arrival","id":id,"transport":transport}}));
                        let owned = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                            "message":{"action":"inspect","transportId":id}}));
                        if owned["processedTransport"] != true {
                            assert_eq!(&row["ordinal"], ordinal, "{row}");
                            assert_eq!(row["exactTransport"], true, "{row}");
                        }
                    }
                    let fresh = second.send_chat("after-second-native-removal", &second_group_id,
                        "native chat after the second installation").await.unwrap();
                    let fresh_id = marmot_worker_runtime::Session::message_id_hex(&fresh);
                    publish(&fresh);
                    due();
                    tick();
                    assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                        "message":{"action":"inspect","transportId":fresh_id}}))["processedTransport"], true);
                    println!("phase3_second_native_removal {}", json!({"pendingRepairAtCustody":remaining,
                        "removedEpoch":removed_epoch,"reopenedEpoch":reopened_epoch,"recoverableInputs":ROWS,
                        "relayCopy":false,"nativePeer":true,"independentIngress":true}));
                    stop_child(&mut worker.0);
                    return;
                }
                // Queue another genuine Welcome before the first repair drains.
                use cgka_traits::app_components::{AppComponentData, NOSTR_ROUTING_COMPONENT_ID,
                    NostrRoutingV1, encode_nostr_routing_v1};
                let original_route = second.conversation_route(&second_group_id).unwrap().0;
                let old_route_input = second.send_chat("accepted-on-original-route", &second_group_id,
                    "accepted input from the earlier installation").await.unwrap();
                let old_route_id = marmot_worker_runtime::Session::message_id_hex(&old_route_input);
                second.qualification_evolve_membership(SendIntent::RemoveMembers {
                    group_id: second_group_id.clone(),
                    members: vec![MemberId::new(hex::decode(account_identity).unwrap())],
                }).await.unwrap();
                let routing = NostrRoutingV1::new([173; 32], vec![relay.url.clone()]).unwrap();
                second.qualification_evolve_membership(SendIntent::UpdateAppComponents {
                    group_id: second_group_id.clone(),
                    updates: vec![AppComponentData { component_id: NOSTR_ROUTING_COMPONENT_ID,
                        data: encode_nostr_routing_v1(&routing).unwrap() }],
                }).await.unwrap();
                assert_ne!(original_route, second.conversation_route(&second_group_id).unwrap().0);
                let package_event = post(json!({"op":"key_package"}));
                let package = marmot_worker_runtime::Session::key_package_from_relay_event(
                    &package_event["event"], account_identity,
                ).unwrap();
                let (_, mut welcomes) = second.qualification_evolve_membership(SendIntent::Invite {
                    group_id: second_group_id.clone(), key_packages: vec![package], initial_admins: Vec::new(),
                }).await.unwrap();
                let later = welcomes.pop().unwrap();
                let later_id = marmot_worker_runtime::Session::message_id_hex(&later);
                assert_eq!(post(json!({"op":"ingest","message":later}))["custody"], "retained");
                assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[later_id]})).is_empty());
                assert_eq!(inspect()["lifecycle"]["refusedRepair"], started["lifecycle"]["refusedRepair"]);
                assert_eq!(offers(), json!([]));
                stop_child(&mut worker.0);
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                let mut ordinal_handoff = false;
                for _ in 0..10 {
                    due();
                    tick();
                    let progress = inspect();
                    if progress["lifecycle"]["custody"] == true && !ordinal_handoff {
                        for (id, original) in &oldest {
                            let owned = arrival(id);
                            if owned["custodyOrdinal"].as_u64() == Some(*original) {
                                assert!(owned["ordinal"].is_null(), "{owned}");
                                ordinal_handoff = true;
                            }
                        }
                    }
                    if progress["lifecycle"]["refusedRepair"].is_null() && progress["replay"].is_null()
                        && progress["lifecycle"]["custody"] == false
                    {
                        break;
                    }
                }
                let finished = inspect();
                assert!(ordinal_handoff, "the release must transfer its exact original arrival ordinal");
                assert!(finished["lifecycle"]["refusedRepair"].is_null(), "{finished}");
                assert!(finished["replay"].is_null(), "{finished}");
                assert_eq!(finished["lifecycle"]["custody"], false, "{finished}");
                for id in &expected {
                    let state = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                        "message":{"action":"inspect","transportId":id}}));
                    assert_eq!(state["processedTransport"], true, "{id}: {state}");
                }
                let later_offer = (0..5).find_map(|_| {
                    due();
                    tick();
                    offers().as_array()?.iter().find(|offer| offer["welcomeId"] == later_id).cloned()
                }).expect("scheduler must promote the exact retained Welcome to a native consent offer");
                let later_epoch = second.epoch(&second_group_id).unwrap();
                assert_eq!(inspect()["epoch"], started["epoch"]);
                assert_eq!(post(json!({"op":"ingest","message":old_route_input}))["custody"], "retained");
                assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[old_route_id]})).is_empty());
                let response = post(json!({"op":"confirm_rejoin","groupIdHex":second_group,
                    "message":{"welcomeId":later_id,"localStateToken":later_offer["localStateToken"]}}));
                assert_eq!(response["installedEpoch"], later_epoch, "{response}");
                assert_eq!(inspect()["lifecycle"]["custody"], true);
                stop_child(&mut worker.0);
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                for _ in 0..5 {
                    due();
                    tick();
                    if inspect()["lifecycle"]["custody"] == false { break; }
                }
                let recovered = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                    "message":{"action":"inspect","transportId":old_route_id}}));
                assert_eq!(recovered["lifecycle"]["custody"], false, "{recovered}");
                let old_route_processed = recovered["processedTransport"] == true;
                if !old_route_processed {
                    let retained = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                        "message":{"action":"fixture_message_arrival","id":old_route_id,"transport":old_route_input}}));
                    assert_eq!(retained["exactTransport"], true, "{retained}");
                }
                assert_eq!(post(json!({"op":"ingest","message":old_route_input}))["custody"], "canonical");
                assert_eq!(inspect()["revision"], recovered["revision"]);
                let follow_up = second.send_chat("serialized-welcome-follow-up", &second_group_id,
                    "new route after serialized installation").await.unwrap();
                publish(&follow_up);
                let mut after_rejoin = Value::Null;
                for _ in 0..5 {
                    due();
                    tick();
                    after_rejoin = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                        "message":{"action":"inspect","transportId":marmot_worker_runtime::Session::message_id_hex(&follow_up)}}));
                    if after_rejoin["processedTransport"] == true { break; }
                }
                assert_eq!(after_rejoin["processedTransport"], true, "{after_rejoin}");
                let old_route_record = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                    "message":{"action":"fixture_message_arrival","id":old_route_id,"transport":old_route_input}}));
                let before_peer_commit = old_route_record();
                let (advance, _) = second.qualification_evolve_membership(SendIntent::SelfUpdate {
                    group_id: second_group_id.clone(),
                }).await.unwrap();
                let advance_id = marmot_worker_runtime::Session::message_id_hex(&advance);
                publish(&advance);
                assert_eq!(query_relay(&worker_dir, &relay.url, &json!({"ids":[advance_id]})).len(), 1);
                let native_epoch = second.epoch(&second_group_id).unwrap();
                for _ in 0..8 {
                    due();
                    tick();
                    if inspect()["epoch"] == native_epoch { break; }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                assert_eq!(inspect()["epoch"], native_epoch, "a genuine signed new-route commit must settle");
                assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[old_route_id]})).is_empty());

                stop_child(&mut worker.0);
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                let chat = second.send_chat("after-new-route-peer-commit", &second_group_id,
                    "native peer traffic after the new route advanced").await.unwrap();
                let chat_projection = native_output_id(second.storage(), &chat);
                publish(&chat);
                let chat_state = || arrival(&chat_projection)["state"].clone();
                for _ in 0..5 {
                    due();
                    tick();
                    if chat_state() == "Processed" { break; }
                }
                assert_eq!(chat_state(), "Processed");
                assert_eq!(inspect()["epoch"], native_epoch);
                let deferred = old_route_record();
                assert_eq!(deferred["state"], "PeelDeferred");
                assert_eq!(deferred["exactTransport"], true);
                assert_eq!(deferred["ordinal"], before_peer_commit["ordinal"]);
                println!("phase3_post_rotation_peer_commit {}", json!({"previousEpoch":later_epoch,
                    "nativeEpoch":native_epoch,"reopenedEpoch":inspect()["epoch"],
                    "laterChatProcessed":true,"oldRouteState":deferred["state"],"oldRouteOrdinal":deferred["ordinal"]}));

                // A genuine removal changes the obligation for the original
                // envelope. MDK fails a terminal copy's deferred rows and
                // releases their quota without changing their identities.
                let deferred_usage = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                    "message":{"action":"fixture_deferred_usage"}}));
                assert_eq!(deferred_usage()["rows"], 1);
                let (removal, _) = second.qualification_evolve_membership(SendIntent::RemoveMembers {
                    group_id: second_group_id.clone(),
                    members: vec![MemberId::new(hex::decode(account_identity).unwrap())],
                }).await.unwrap();
                publish(&removal);
                stop_child(&mut worker.0);
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                for _ in 0..8 {
                    due();
                    tick();
                    if inspect()["lifecycle"]["removed"] == true { break; }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                assert_eq!(inspect()["lifecycle"]["removed"], true);
                assert_eq!(inspect()["epoch"], second.epoch(&second_group_id).unwrap());
                let retired = old_route_record();
                assert_eq!(retired["state"], "Failed");
                assert_eq!(retired["ordinal"], deferred["ordinal"]);
                assert_eq!(retired["exactTransport"], true);
                assert_eq!(deferred_usage()["rows"], 0);
                assert_eq!(deferred_usage()["bytes"], 0);
                assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[old_route_id]})).is_empty());
                println!("phase3_old_route_native_retirement {}", json!({
                    "epoch":inspect()["epoch"],"ordinal":retired["ordinal"],"disposition":retired["state"],
                    "exactTransport":true,"relayInputAvailable":false,"deferredRows":0,"deferredBytes":0
                }));
                println!("phase3_serial_installations {}", json!({"firstEpoch":started["epoch"],"nextEpoch":later_epoch,
                    "welcomeAvailableFromRelay":false,"repairRemainingWhenQueued":remaining,
                    "oldRouteCanonicalOwnership":true,"oldRouteProcessedAtHandoff":old_route_processed,"newRouteIngress":true}));
                println!("phase3_refused_repair {}", json!({"signedInputs":ROWS,"legacyDispositions":ROWS,
                    "recoveredWithoutRelay":ROWS,"exactOrdinalHandoff":ordinal_handoff,"initialRepair":started["lifecycle"]["refusedRepair"],
                    "databaseBytes":finished["databaseBytes"]}));
            }
        }
        println!("phase3_mwil_inbox_welcome {}", json!({"relayAvailableAtProcessing":false,"epoch":joined["epoch"],
            "imageCount":joined["snapshots"].as_array().unwrap().len(),"custodyTrace":inbox["custodyTrace"],"duplicateAccepted":0}));
        stop_child(&mut worker.0);
        return;
    }
    if matches!(scenario, Scenario::Ordinary | Scenario::Outbound) {
        let server = Keys::generate();
        let server_hex = server.public_key().to_hex();
        let token = b"isolated-mwil-device";
        let encrypted = push::encrypt_token(Platform::Fcm, token, &server_hex).unwrap();
        let mut wake = token_record(&group, &orders.public_key_hex(), orders.own_leaf(&group_id).unwrap(),
            &server_hex, &relay.url, token, &encrypted);
        wake.owner_sig = push::sign_owner_proof(orders.keys(), &wake, false).unwrap();
        publish_gossip(&worker_dir, &relay.url, &scratch.0, &orders, &group_id, 447,
            &json!({"v":"marmot-push-v1","tokens":[gossip_entry(&wake)]}).to_string()).await;
        // Run normal sync and let its owned Welcome output settle before send.
        query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        tick();
        let before = post(json!({"op":"readiness"}));
        assert_eq!(before["storageFormat"], "granular_live_v5_inactive");
        let mut observed_pushes = std::collections::BTreeSet::new();
        for (blocked_group, same_conversation) in [(None, false), (Some(&second_group), false), (Some(&group), true)] {
            if let Some(blocked_group) = blocked_group {
                let operation = format!("foreground-update-{}", if same_conversation { "same" } else { "independent" });
                let update = post(json!({"op":"self_update","groupIdHex":blocked_group,"operationId":operation}));
                for index in 0..4 {
                    let input = if same_conversation {
                        orders.send_chat(&group_id, &format!("foreground deferred backlog {index}")).await.unwrap()
                    } else {
                        second.send_chat(&format!("during-foreground-{index}"), &second_group_id, "independent replay").await.unwrap()
                    };
                    assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":blocked_group,
                        "message":{"action":"ingest","transport":input,"deferProjection":true,"verifyReplayInput":true}}))["retainedRaw"], true);
                }
                assert_eq!(post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
                    "role":"message","outcome":"relay_accepted","eventId":update["messageEventId"],
                    "attemptId":operation,"relay":relay.url
                }}))["phase"], "relay_accepted");
                if same_conversation {
                    orders.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
                    orders.settle(&group_id).await.unwrap();
                    let committed = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                        "message":{"action":"inspect"}}));
                    assert_eq!(committed["epoch"], orders.epoch(&group_id).unwrap());
                }
                stop_child(&mut worker.0);
                let fault = format!("DROP_RECOVERY_RESPONSE = \"0\"\nREFUSE_OUTPUT_GROUP = \"{blocked_group}\"");
                fs::write(&config, config_text.replace("DROP_RECOVERY_RESPONSE = \"1\"", &fault)).unwrap();
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            }
            let alert = worker_json(&format!("{endpoint}/v1/diagnostics/test-alert"), Some(&json!({
                "projectId":"orders","transport":"marmot","dispatch":"scheduled"
            })));
            assert_eq!(alert["queueStatus"], "queued", "{alert}");
            let id = alert["alertId"].as_str().unwrap();
            let sql = format!("SELECT payload_text,message_state,push_state,message_event_id,transport_disposition,message_updated_at-created_at AS ms FROM alert_outbox WHERE id='{id}'");
            let mut row = Value::Null;
            for attempt in 0..6 {
                query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
                query(&format!("UPDATE alert_outbox SET next_attempt_at = 0 WHERE id='{id}'"));
                tick();
                row = query(&sql)[0].clone();
                if same_conversation && attempt == 0 {
                    assert_ne!(row["transport_disposition"], "settled", "alert bypassed the selected conversation's pending output");
                    assert_ne!(row["message_state"], "relay_accepted", "blocked alert published before recovery");
                }
                if row["transport_disposition"] == "settled" { break; }
            }
            assert_eq!(row["message_state"], "relay_accepted", "{row}");
            assert_eq!(row["push_state"], "relay_accepted", "{row}");
            assert_eq!(row["transport_disposition"], "settled", "{row}");
            if blocked_group.is_none() {
                let log = fs::read_to_string(scratch.0.join("watchdog-wrangler.log")).unwrap();
                let lost = json!({"fixtureAmbiguousPreparation": row["message_event_id"]});
                assert!(log.contains(&lost.to_string()), "retry did not publish the exact committed event");
            }
            let events = query_relay(&worker_dir, &relay.url, &json!({"kinds":[445],"ids":[row["message_event_id"]]}));
            assert_eq!(events.len(), 1);
            assert_eq!(orders.ingest(retrieved_transport(events[0].clone())).await.unwrap(), [row["payload_text"].as_str().unwrap()]);
            let pushes = query_relay(&worker_dir, &relay.url, &json!({"kinds":[1059],"#p":[server_hex]}));
            let fresh = pushes.into_iter().filter(|event| observed_pushes.insert(event["id"].as_str().unwrap().to_owned())).collect::<Vec<_>>();
            assert_eq!(fresh.len(), 1);
            let event: nostr::prelude::Event = serde_json::from_value(fresh[0].clone()).unwrap();
            event.verify().unwrap();
            let trigger = UnwrappedGift::from_gift_wrap(&server, &event).unwrap();
            assert_eq!(trigger.rumor.kind, Kind::Custom(446));
            let body = base64::engine::general_purpose::STANDARD.decode(&trigger.rumor.content).unwrap();
            assert!(body.windows(encrypted.len()).any(|bytes| bytes == encrypted));
            println!("phase3_mwil_scheduled_alert {}", json!({"relayLatencyMs":row["ms"],"chat":true,"push":true,"settled":true,"duringIndependentRecovery":blocked_group.is_some() && !same_conversation,"afterSelectedRecovery":same_conversation}));
            if blocked_group.is_some() && !same_conversation {
                let output = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                    "message":{"action":"output_page"}}));
                assert_eq!(output()["events"].as_array().unwrap().len(), 4, "foreground alert did not settle while the independent queue was blocked");
                for _ in 0..3 {
                    query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
                    tick();
                    if output()["events"] == json!([]) { break; }
                }
                assert_eq!(output()["events"], json!([]));
            }
        }
        if let Some(enabled) = retention_run {
            // Advance the actual scheduled handler without waiting for wall
            // clock lease intervals. Keep the workload and restart identical
            // for the enabled and disabled runs.
            let alerts = std::env::var("MARMOT_INTEROP_RETENTION_ALERTS").map_or(80, |value| {
                let count = value.parse::<usize>().expect("retention alert count");
                assert!(matches!(count, 80 | 240));
                count
            });
            let started = Instant::now();
            let mut queue_latency_ms = Vec::new();
            for index in 0..alerts {
                if index == alerts / 2 || index == 80 || index == 160 {
                    stop_child(&mut worker.0);
                    profile_phase3_sqlite(&persist, &format!("sched-retention-{enabled}-{index}"), false);
                    worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                }
                // Seed the normal outbox shape in the synthetic database. The
                // operator test endpoint is deliberately limited to three
                // alerts, so use the same dispatch boundary without changing
                // its rate limit or pretending this burst is wall-clock load.
                let id = format!("alt_6728f069-ae70-4e56-aeee-{index:012x}");
                let now = marmot_worker_runtime::clock::unix_ms();
                query(&format!("INSERT INTO alert_outbox (id, alert_class, monitor_id, project_id, dedupe_key,
                    destination, severity, state, payload_text, attempt_count, next_attempt_at, created_at,
                    updated_at, logical_id) VALUES ('{id}', 'test', 'test-orders', 'orders', 'phase4:{id}',
                    'marmot', 'info', 'queued', 'Phase 4 retention sample {index}', 0, {now}, {now}, {now}, '{id}')"));
                let sql = format!("SELECT payload_text,message_state,push_state,message_event_id,push_event_id,transport_disposition,message_updated_at-created_at AS ms FROM alert_outbox WHERE id='{id}'");
                let mut row = Value::Null;
                for _ in 0..5 {
                    query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
                    query(&format!("UPDATE alert_outbox SET next_attempt_at = 0 WHERE id='{id}'"));
                    tick();
                    row = query(&sql)[0].clone();
                    if row["transport_disposition"] == "settled" {
                        break;
                    }
                }
                assert_eq!(row["transport_disposition"], "settled", "{row}");
                assert_eq!(row["message_state"], "relay_accepted", "{row}");
                assert_eq!(row["push_state"], "relay_accepted", "{row}");
                let chat = query_relay(&worker_dir, &relay.url, &json!({"ids":[row["message_event_id"]]}));
                assert_eq!(chat.len(), 1);
                assert_eq!(orders.ingest(retrieved_transport(chat[0].clone())).await.unwrap(),
                    [row["payload_text"].as_str().unwrap()]);
                let push = query_relay(&worker_dir, &relay.url, &json!({"ids":[row["push_event_id"]]}));
                assert_eq!(push.len(), 1);
                let event: nostr::prelude::Event = serde_json::from_value(push[0].clone()).unwrap();
                event.verify().unwrap();
                assert_eq!(UnwrappedGift::from_gift_wrap(&server, &event).unwrap().rumor.kind, Kind::Custom(446));
                queue_latency_ms.push(row["ms"].as_u64().unwrap());
            }
            query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
            tick();
            let capacity = post(json!({"op":"readiness"}))["storageCapacity"].clone();
            assert_eq!(capacity["retentionPolicy"]["compactSettledChat"], enabled);
            assert_eq!(capacity["activeJournal"]["used"], 64);
            assert_eq!(capacity["unresolvedJournal"]["used"], 0);
            assert_eq!(capacity["settlementReserveDeficitBytes"], 0);
            queue_latency_ms.sort_unstable();
            println!("phase4_scheduled_retention {}", json!({"alerts":alerts,"compactEnabled":enabled,
                "elapsedMs":started.elapsed().as_millis(),"queueP50Ms":queue_latency_ms[alerts / 2],
                "queueMaxMs":queue_latency_ms.last(),"activeJournal":capacity["activeJournal"]["used"],
                "retiredOperations":capacity["retiredOperations"],"sqliteBytes":capacity["sqliteDatabaseBytes"],
                "settlementReserveBytes":capacity["settlementReserveBytes"]}));
        }
        stop_child(&mut worker.0);
        if let Some(enabled) = retention_run {
            profile_phase3_sqlite(&persist, if enabled { "sched-retention-on" } else { "sched-retention-off" }, false);
        }
        return;
    }
    if matches!(scenario, Scenario::IncomingRemovals | Scenario::ProposalHydration) {
        use cgka_traits::app_components::{AppComponentData, NOSTR_ROUTING_COMPONENT_ID, NostrRoutingV1, encode_nostr_routing_v1};
        use cgka_traits::capabilities::{Capability, CapabilityRequirement, Feature, RequirementLevel};
        use cgka_traits::engine::{CgkaEngine, CreateGroupRequest};
        use cgka_traits::message::{MessageState, StoredMessagePayload};
        use cgka_traits::{SendIntent, SendResult};
        let mixed = scenario == Scenario::IncomingRemovals
            && std::env::var("MARMOT_INTEROP_MIXED_SELF_REMOVE").as_deref() == Ok("1");
        let terminal = scenario == Scenario::IncomingRemovals
            && std::env::var("MARMOT_INTEROP_COMPOUND_REMOVAL").as_deref() == Ok("1");
        let count = if mixed { 2 } else if scenario == Scenario::ProposalHydration {
            65
        } else {
            std::env::var("MARMOT_INTEROP_REFERENCE_REMOVALS").map_or(1, |value| value.parse::<usize>().unwrap())
        };
        assert!(!terminal || count == 129, "compound terminal fixture must cross the proposal mutation envelope");
        let mut features = cgka_engine::FeatureRegistry::new();
        if mixed {
            features.register(Feature("self-remove"), CapabilityRequirement {
                requires: Capability::Proposal(10), level: RequirementLevel::Optional, description: "MIP-03",
            });
        }
        let client = || OfficialRecipient::generate().unwrap().with_app_capabilities(features.clone(), vec![]);
        let author = client();
        let alternate_observer = mixed.then(client);
        let observer = alternate_observer.as_ref().unwrap_or(&orders);
        let leaver = mixed.then(client);
        let native_package = |event: &Value, owner: &str| {
            marmot_worker_runtime::Session::key_package_from_relay_event(event, owner).unwrap()
        };
        let mut packages = vec![native_package(&account_package["event"], account_identity),
            native_package(&signed_qualification_package(observer).await, &observer.public_key_hex())];
        let mut removed = Vec::new();
        let mut added = Vec::new();
        if let Some(leaver) = &leaver {
            packages.push(native_package(&signed_qualification_package(leaver).await, &leaver.public_key_hex()));
            removed.push(hex::decode(account_identity).unwrap());
        } else {
            if terminal {
                removed.push(hex::decode(account_identity).unwrap());
            }
            for _ in removed.len()..count {
                let peer = OfficialRecipient::generate().unwrap();
                added.push(native_package(&signed_qualification_package(&peer).await, &peer.public_key_hex()));
                removed.push(peer.keys().public_key().to_bytes().to_vec());
            }
        }
        let (id, created) = author.qualification_engine().unwrap().create_group(CreateGroupRequest {
            name: "synthetic authorized by-reference removal".into(),
            description: String::new(),
            members: packages,
            required_features: vec![],
            app_components: vec![AppComponentData {
                component_id: NOSTR_ROUTING_COMPONENT_ID,
                data: encode_nostr_routing_v1(&NostrRoutingV1::new([0x62; 32], vec![relay.url.clone()]).unwrap()).unwrap(),
            }],
            initial_admins: vec![],
        }).await.unwrap();
        let SendResult::FoundingGroupCreated { welcomes } = created else { panic!("expected native founding") };
        let welcome_for = |account: &[u8]| welcomes.iter().find(|welcome| {
            matches!(&welcome.envelope, TransportEnvelope::Welcome { recipient } if recipient.as_slice() == account)
        }).unwrap().clone();
        observer.join_welcome(welcome_for(&observer.keys().public_key().to_bytes())).await.unwrap();
        let remote_welcome = welcome_for(&hex::decode(account_identity).unwrap());
        publish_value(&worker_dir, &relay.url, &scratch.0,
            &marmot_worker_runtime::Session::transport_json(&remote_welcome).unwrap());
        let group = hex::encode(id.as_slice());
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        let inspect_body = json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"inspect"}});
        let inspect = || post(inspect_body.clone());
        let row = |message_id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"fixture_message_arrival","id":message_id,"payloadDigest":true}}));
        for _ in 0..8 {
            due();
            tick();
            if post_status(inspect_body.clone()).0 == 200 { break; }
        }
        // Establish the observers with a normal two-device Welcome. Add the
        // proposal targets in genuine native generations independently of the
        // eventual same-epoch proposal cohort.
        let mut founder = author.qualification_engine().unwrap();
        for batch in added.chunks(16) {
            let result = founder.send(SendIntent::Invite {
                group_id: id.clone(), key_packages: batch.to_vec(), initial_admins: Vec::new(),
            }).await.unwrap();
            let SendResult::GroupEvolution { msg, pending, .. } = result else { panic!("expected a native Add commit") };
            founder.confirm_published(pending).await.unwrap();
            observer.ingest(msg.clone()).await.unwrap();
            observer.settle(&id).await.unwrap();
            publish_value(&worker_dir, &relay.url, &scratch.0,
                &marmot_worker_runtime::Session::transport_json(&msg).unwrap());
            let target = observer.epoch(&id).unwrap();
            for _ in 0..10 {
                due();
                tick();
                if inspect()["epoch"] == target { break; }
                tokio::time::sleep(Duration::from_millis(350)).await;
            }
            assert_eq!(inspect()["epoch"], target, "native add did not prepare the proposal cohort");
        }
        drop(founder);
        let source = observer.epoch(&id).unwrap();
        assert_eq!(inspect()["epoch"], source);
        let cold_chat = observer.send_chat(&id, "native application after proposal hydration").await.unwrap();
        let cold_chat_id = native_output_id(observer.storage(), &cold_chat);
        let self_remove = if let Some(leaver) = leaver {
            leaver.join_welcome(welcome_for(&leaver.keys().public_key().to_bytes())).await.unwrap();
            let SendResult::Proposal { msg, .. } = leaver.qualification_engine().unwrap().send(
                SendIntent::Leave { group_id: id.clone() },
            ).await.unwrap() else { panic!("expected a native SelfRemove") };
            Some(msg)
        } else { None };
        let (proposals, commit) = native_removals_by_reference(&author, &id, &removed, self_remove).await;
        let usage = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"fixture_deferred_usage"}}));
        let mut deferred = std::collections::BTreeMap::new();
        let mut deferred_bytes = 0;
        if terminal {
            for (_, proposal) in &proposals {
                observer.ingest(proposal.clone()).await.unwrap();
            }
            observer.ingest(commit.clone()).await.unwrap();
            observer.settle(&id).await.unwrap();
            assert_eq!(observer.epoch(&id).unwrap(), source + 1);
            // The observing native peer is already on the post-removal epoch.
            // Keep its genuine later traffic ahead of the Watchdog's installed copy.
            for index in 0..65 {
                let future = observer.send_chat(&id, &format!("application from the post-removal epoch {index}")).await.unwrap();
                let transport_id = marmot_worker_runtime::Session::message_id_hex(&future);
                deferred_bytes += StoredMessagePayload::raw_transport(future.clone()).encode().unwrap().len();
                assert_eq!(post(json!({"op":"ingest","message":future}))["custody"], "retained");
                assert!(deferred.insert(transport_id, Value::Null).is_none());
                if deferred.len() % 8 == 0 {
                    // Drain custody between bursts to stay within its admitted queue bound.
                    for _ in 0..4 {
                        due();
                        tick();
                        if usage()["rows"] == deferred.len() { break; }
                    }
                    assert_eq!(usage()["rows"], deferred.len());
                }
            }
            for _ in 0..deferred.len().div_ceil(8) + 10 {
                due();
                tick();
                if usage()["rows"] == deferred.len() { break; }
            }
            for (id, original) in &mut deferred {
                *original = row(id);
                assert_eq!(original["state"], "PeelDeferred");
                assert_eq!(original["hasDeferredPeel"], true);
            }
            assert_eq!(usage()["rows"], deferred.len());
            assert_eq!(usage()["bytes"], deferred_bytes);
        }
        let started = Instant::now();
        let mut before = std::collections::BTreeMap::new();
        for (proposal_id, proposal) in proposals {
            if !terminal { observer.ingest(proposal.clone()).await.unwrap(); }
            let signed = marmot_worker_runtime::Session::transport_json(&proposal).unwrap();
            publish_value(&worker_dir, &relay.url, &scratch.0, &signed);
            assert!(before.insert(proposal_id, Value::Null).is_none());
        }
        for _ in 0..count.div_ceil(8) + 10 {
            due();
            tick();
            for (id, previous) in &mut before {
                if previous.is_null() {
                    let current = row(id);
                    if current["state"] == "Created" { *previous = current; }
                }
            }
            if before.values().all(|row| row["ordinal"].is_u64()) { break; }
        }
        let retained = before.values().filter(|row| row["ordinal"].is_u64()).count();
        let blocked = (retained != count).then(|| post_status(json!({"op":"recover_replay"})));
        assert_eq!(retained, count, "complete native proposal custody must remain processable: {blocked:?}");
        assert_eq!(inspect()["epoch"], source);
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        assert_eq!(post(json!({"op":"ingest","message":cold_chat}))["custody"], "retained");
        for _ in 0..8 {
            due();
            tick();
            if row(&cold_chat_id)["state"] == "Processed" { break; }
        }
        let cold_row = row(&cold_chat_id);
        let blocked = (cold_row["state"] != "Processed").then(|| post_status(json!({"op":"recover_replay"})));
        assert_eq!(cold_row["state"], "Processed", "application could not advance after cold proposal hydration: {blocked:?}");
        println!("phase3_cold_hydrated_proposal_group {}", json!({"proposals":count,"epoch":source,"signedApplicationProcessed":true}));
        if scenario == Scenario::ProposalHydration {
            for (id, previous) in &before {
                let current = row(id);
                for field in ["state", "ordinal", "payloadDigest"] { assert_eq!(current[field], previous[field]); }
            }
            stop_child(&mut worker.0);
            return;
        }
        if !terminal {
            observer.ingest(commit.clone()).await.unwrap();
            observer.settle(&id).await.unwrap();
        }
        assert_eq!(observer.epoch(&id).unwrap(), source + 1);
        for proposal_id in before.keys() {
            let id = MessageId::new(hex::decode(proposal_id).unwrap());
            assert_eq!(observer.storage().get_message(&id).unwrap().state, MessageState::Processed);
        }
        let verify_terminal = |completed: bool| {
            if terminal {
                assert_eq!(inspect()["lifecycle"]["removed"], completed);
                assert_eq!(usage()["rows"], if completed { 0 } else { deferred.len() });
                assert_eq!(usage()["bytes"], if completed { 0 } else { deferred_bytes });
                for (id, original) in &deferred {
                    let current = row(id);
                    assert_eq!(current["state"], if completed { "Failed" } else { "PeelDeferred" });
                    assert_eq!(current["hasDeferredPeel"], !completed);
                    assert_eq!(current["ordinal"], original["ordinal"]);
                    assert_eq!(current["payloadDigest"], original["payloadDigest"]);
                }
            }
        };
        let signed = marmot_worker_runtime::Session::transport_json(&commit).unwrap();
        let qualify = matches!(count, 65 | 126 | 129);
        if qualify {
            assert_eq!(post(json!({"op":"fixture_arm_convergence_failure"}))["armed"], true);
        }
        publish_value(&worker_dir, &relay.url, &scratch.0, &signed);
        let recovery_log = scratch.0.join("watchdog-wrangler.log");
        let mut seed = None;
        let mut rollback = false;
        let mut cycles = 0;
        for _ in 0..12 {
            due();
            tick();
            cycles += 1;
            if qualify {
                let log = fs::read_to_string(&recovery_log).unwrap();
                if seed.is_none() {
                    if let Some(preparation) = fixture_recovery(&log, "fixtureConvergenceSeed") {
                        assert_eq!(inspect()["epoch"], source);
                        assert_eq!(preparation["state"], "selector_pending");
                        assert!(preparation["matchedRows"].as_u64().unwrap() > 0);
                        if count >= 126 {
                            // The retained committed edges and these native proposals
                            // jointly span more rows than the old token could carry.
                            assert!(preparation["matchedRows"].as_u64().unwrap() >= 128);
                            assert!(preparation["checkpointBytes"].as_u64().unwrap() > 12 * 1024);
                        }
                        seed = Some(preparation);
                        stop_child(&mut worker.0);
                        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                        assert_eq!(inspect()["epoch"], source);
                        let independent = second.send_chat("independent-during-seed", &second_group_id,
                            "independent chat while the proposal seed is pending").await.unwrap();
                        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                            "message":{"action":"ingest","transport":independent}}))["chats"],
                            json!(["independent chat while the proposal seed is pending"]));
                        continue;
                    }
                }
                if !rollback && log.contains("fixtureConvergenceRolledBack") {
                    assert_eq!(inspect()["epoch"], source);
                    verify_terminal(false);
                    for (id, previous) in &before {
                        let current = row(id);
                        for field in ["state", "ordinal", "payloadDigest"] {
                            assert_eq!(current[field], previous[field]);
                        }
                    }
                    rollback = true;
                }
            }
            if inspect()["epoch"] == source + 1 { break; }
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
        let installed = inspect()["epoch"].clone();
        let blocked = (installed != source + 1).then(|| post_status(json!({"op":"recover_replay"})));
        assert_eq!(installed, source + 1, "by-reference native commit remains unresolved: {blocked:?}");
        verify_terminal(true);
        if count == 129 {
            // Effective native states must already be visible before the
            // scheduled writer materializes the older proposal bodies.
            assert_eq!(inspect()["lifecycle"]["supersession"], true);
            for (id, previous) in &before {
                let current = row(id);
                assert_eq!(current["state"], "Processed");
                assert_eq!(current["ordinal"], previous["ordinal"]);
                assert_eq!(current["payloadDigest"], previous["payloadDigest"]);
            }
        }
        if qualify {
            assert!(rollback, "the large canonical transaction was never rolled back");
            let trace = fixture_recovery(&fs::read_to_string(&recovery_log).unwrap(), "fixtureConvergenceApplied").unwrap();
            println!("phase3_large_native_seed {}", json!({"preparation":seed.unwrap(),"apply":trace,
                "restarted":true,"rollback":true,"databaseBytes":inspect()["databaseBytes"]}));
            let original = inspect()["epoch"].clone();
            if count == 129 {
                stop_child(&mut worker.0);
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                assert_eq!(inspect()["epoch"], original);
                assert_eq!(inspect()["lifecycle"]["supersession"], true);
                assert_eq!(row(before.keys().next().unwrap())["state"], "Processed");
                verify_terminal(true);
            }
            let duplicate = post(json!({"op":"ingest","message":commit}));
            assert_eq!(duplicate["custody"], "canonical");
            assert_eq!(duplicate["chats"], json!([]));
            due();
            tick();
            assert_eq!(inspect()["epoch"], original);
            if count == 129 {
                let mut sweeps = 1;
                while inspect()["lifecycle"]["supersession"] == true && sweeps < 8 {
                    due();
                    tick();
                    sweeps += 1;
                }
                assert_eq!(inspect()["lifecycle"]["supersession"], false);
                verify_terminal(true);
                println!("phase3_native_proposal_cutover {}", json!({"proposals":count,"sweepCycles":sweeps,
                    "exactAfterRestart":true,"databaseBytes":inspect()["databaseBytes"]}));
            }
        }
        for (id, previous) in &before {
            let current = row(id);
            assert_eq!(current["state"], "Processed", "{current}");
            assert_eq!(current["ordinal"], previous["ordinal"]);
            assert_eq!(current["payloadDigest"], previous["payloadDigest"]);
        }
        let (follow_peer, follow_group) = if mixed || terminal { (&orders, &group_id) } else { (observer, &id) };
        if mixed { assert_eq!(inspect()["lifecycle"]["removed"], true); }
        let follow = follow_peer.send_chat(follow_group, "native peer after by-reference removal").await.unwrap();
        let follow_id = native_output_id(follow_peer.storage(), &follow);
        publish_value(&worker_dir, &relay.url, &scratch.0,
            &marmot_worker_runtime::Session::transport_json(&follow).unwrap());
        let follow_row = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":hex::encode(follow_group.as_slice()),
            "message":{"action":"fixture_message_arrival","id":follow_id}}));
        for _ in 0..8 {
            due();
            tick();
            if follow_row()["state"] == "Processed" { break; }
        }
        assert_eq!(follow_row()["state"], "Processed");
        println!("phase3_native_removals_by_reference {}", json!({"proposals":count,"originalOrdinals":true,
            "mixedSelfRemove":mixed,"nativePeerAgreement":true,"coldReopen":true,"schedulerCycles":cycles,"elapsedMs":started.elapsed().as_millis(),
            "deferredRowsRetired":deferred.len(),"deferredBytesReleased":deferred_bytes}));
        stop_child(&mut worker.0);
        return;
    }
    if scenario == Scenario::IncomingProposals {
        use cgka_traits::app_components::{AppComponentData, NOSTR_ROUTING_COMPONENT_ID, NostrRoutingV1, encode_nostr_routing_v1};
        use cgka_traits::capabilities::{Capability, CapabilityRequirement, Feature, RequirementLevel};
        use cgka_traits::engine::{CgkaEngine, CreateGroupRequest};
        use cgka_traits::{SendIntent, SendResult};
        let mut features = cgka_engine::FeatureRegistry::new();
        let self_remove = |level| CapabilityRequirement {
            requires: Capability::Proposal(10),
            level,
            description: "MIP-03",
        };
        features.register(Feature("self-remove"), self_remove(RequirementLevel::Optional));
        let author = OfficialRecipient::generate().unwrap().with_app_capabilities(features.clone(), vec![]);
        let mut native = author.qualification_engine().unwrap();
        let watcher_package = marmot_worker_runtime::Session::key_package_from_relay_event(
            &account_package["event"], account_identity,
        ).unwrap();
        let peer = OfficialRecipient::generate().unwrap().with_app_capabilities(features.clone(), vec![]);
        let signed = signed_qualification_package(&peer).await;
        let peer_package = marmot_worker_runtime::Session::key_package_from_relay_event(
            &signed, &peer.public_key_hex(),
        ).unwrap();
        let request = CreateGroupRequest {
            name: "synthetic native proposal observer".into(),
            description: String::new(),
            members: vec![watcher_package, peer_package],
            required_features: vec![],
            app_components: vec![AppComponentData {
                component_id: NOSTR_ROUTING_COMPONENT_ID,
                data: encode_nostr_routing_v1(&NostrRoutingV1::new([0x61; 32], vec![relay.url.clone()]).unwrap()).unwrap(),
            }],
            initial_admins: vec![],
        };
        features.register(Feature("self-remove"), self_remove(RequirementLevel::Required));
        let requires_self_remove = OfficialRecipient::generate().unwrap().with_app_capabilities(features, vec![]);
        let rejected = requires_self_remove.qualification_engine().unwrap().create_group(request.clone()).await;
        assert!(matches!(rejected, Err(cgka_traits::error::EngineError::MissingRequiredCapabilities { .. })), "{rejected:?}");
        let (id, created) = native.create_group(request).await.unwrap();
        let SendResult::FoundingGroupCreated { welcomes } = created else { panic!("expected native founding") };
        let welcome_for = |account: &[u8]| welcomes.iter().find(|welcome| {
            matches!(&welcome.envelope, TransportEnvelope::Welcome { recipient } if recipient.as_slice() == account)
        }).unwrap().clone();
        let group = hex::encode(id.as_slice());
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"inspect"}}));
        let row = |message_id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"fixture_message_arrival","id":message_id,"payloadDigest":true}}));
        let signed = marmot_worker_runtime::Session::transport_json(&welcome_for(&hex::decode(account_identity).unwrap())).unwrap();
        publish_value(&worker_dir, &relay.url, &scratch.0, &signed);
        for _ in 0..8 {
            due();
            tick();
        }
        let epoch = native.group_record(&id).unwrap().epoch;
        assert_eq!(inspect()["epoch"], epoch.0);
        let started = Instant::now();
        peer.join_welcome(welcome_for(&peer.keys().public_key().to_bytes())).await.unwrap();
        let SendResult::Proposal { msg, .. } = peer.qualification_engine().unwrap().send(
            SendIntent::Leave { group_id: id.clone() },
        ).await.unwrap() else { panic!("expected a genuine SelfRemove proposal") };
        let proposal = native_output_id(peer.storage(), &msg);
        let signed = marmot_worker_runtime::Session::transport_json(&msg).unwrap();
        native.ingest(msg).await.unwrap();
        publish_value(&worker_dir, &relay.url, &scratch.0, &signed);
        for _ in 0..8 {
            due();
            tick();
            if row(&proposal)["state"] == "Created" { break; }
        }
        let previous = row(&proposal);
        assert_eq!(previous["state"], "Created", "{previous}");
        assert!(previous["ordinal"].is_u64(), "{previous}");
        assert_eq!(inspect()["epoch"], epoch.0);
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        tokio::time::sleep(Duration::from_millis(1300)).await;
        let error = native.advance_convergence(&id).await.unwrap_err();
        assert!(error.to_string().contains("UnsupportedProposalType"), "{error}");
        assert!(native.drain_auto_publish().is_empty());
        assert_eq!(native.group_record(&id).unwrap().epoch, epoch);
        let chat = orders.send_chat(&group_id, "independent ingress while SelfRemove waits").await.unwrap();
        let chat_id = native_output_id(orders.storage(), &chat);
        let signed = marmot_worker_runtime::Session::transport_json(&chat).unwrap();
        publish_value(&worker_dir, &relay.url, &scratch.0, &signed);
        let independent = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":hex::encode(group_id.as_slice()),
            "message":{"action":"fixture_message_arrival","id":chat_id}}));
        for _ in 0..8 {
            due();
            tick();
            if independent()["state"] == "Processed" { break; }
        }
        assert_eq!(independent()["state"], "Processed");
        let reopened = row(&proposal);
        for field in ["state", "ordinal", "payloadDigest"] { assert_eq!(reopened[field], previous[field]); }
        assert_eq!(inspect()["epoch"], epoch.0);
        println!("phase3_stock_self_remove_scope {}", json!({"requiredGroupAdmissionRefused":true,
            "nativeCommitUnsupported":true,"retainedDisposition":reopened["state"],"originalOrdinal":reopened["ordinal"],
            "coldReopen":true,"independentIngress":true,"elapsedMs":started.elapsed().as_millis()}));
        stop_child(&mut worker.0);
        return;
    }
    if matches!(scenario, Scenario::DenseCommitGraph | Scenario::NativeYield | Scenario::BufferedCustody) {
        let verify_yield = scenario == Scenario::NativeYield;
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"inspect"}}));
        let row = |id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_message_arrival","id":id}}));
        due();
        tick();
        let epoch = inspect()["epoch"].as_u64().unwrap();
        let snapshot_key = [0x73; 32];
        let snapshot_project = "synthetic-competing-commit-source";
        let native_source = second.seal(&snapshot_key, snapshot_project).unwrap();
        let author = second.public_key_hex();
        if scenario == Scenario::BufferedCustody {
            let (first, _) = second.qualification_evolve_membership(cgka_traits::SendIntent::SelfUpdate {
                group_id: second_group_id.clone(),
            }).await.unwrap();
            let first_id = native_output_id(second.storage(), &first);
            publish_value(&worker_dir, &relay.url, &scratch.0,
                &marmot_worker_runtime::Session::transport_json(&first).unwrap());
            for _ in 0..8 {
                tokio::time::sleep(Duration::from_millis(350)).await;
                due();
                tick();
                let settled = inspect();
                if settled["epoch"] == epoch + 1 && settled["replay"].is_null() { break; }
            }
            assert_eq!(inspect()["epoch"], epoch + 1);
            assert_eq!(row(&first_id)["state"], "Processed");
            assert_eq!(post(json!({"op":"recover_replay"}))["recovery"]["state"], "idle");

            // Admit a genuine rival to the settled Commit from the same source epoch.
            // Its only copy moves from ordinary custody to native convergence.
            let late_branch = marmot_worker_runtime::Session::open(
                &snapshot_key, snapshot_project, &author, &native_source,
            ).unwrap();
            let (late, _) = late_branch.qualification_evolve_membership(cgka_traits::SendIntent::SelfUpdate {
                group_id: second_group_id.clone(),
            }).await.unwrap();
            let late_id = native_output_id(late_branch.storage(), &late);
            assert_ne!(late_id, first_id);
            assert_eq!(post(json!({"op":"ingest","message":late}))["custody"], "retained");
            assert!(row(&late_id)["state"].is_null());
            let mut transfer = post(json!({"op":"recover_replay"}));
            for _ in 0..8 {
                if transfer["recovery"]["custody"] == 1 { break; }
                assert_eq!(transfer["recovery"]["state"], "selector_pending", "{transfer}");
                assert!(row(&late_id)["state"].is_null());
                transfer = post(json!({"op":"recover_replay"}));
            }
            assert_eq!(transfer["recovery"]["custody"], 1, "{transfer}");
            let buffered = row(&late_id);
            assert_eq!(buffered["state"], "Created", "{buffered}");
            let owned = inspect();
            assert_eq!(owned["lifecycle"]["custody"], false);
            assert_eq!(owned["replay"]["converge"], true, "buffered Commit lost recovery: {owned}");
            stop_child(&mut worker.0);
            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            assert_eq!(inspect()["replay"], owned["replay"]);
            assert_eq!(row(&late_id), buffered);
            for _ in 0..8 {
                tokio::time::sleep(Duration::from_millis(350)).await;
                due();
                tick();
                if inspect()["replay"].is_null() { break; }
            }
            let classified = row(&late_id);
            assert_eq!(classified["ordinal"], buffered["ordinal"]);
            assert!(matches!(classified["state"].as_str(), Some("Processed" | "ConvergenceDeferred")), "{classified}");
            assert_eq!(post(json!({"op":"recover_replay"}))["recovery"]["state"], "idle");
            println!("phase3_buffered_custody_wake {}", json!({
                "ordinal":classified["ordinal"],"state":classified["state"],"coldRestart":true,
            }));
            stop_child(&mut worker.0);
            return;
        }
        let rows = if verify_yield { 65 } else {
            std::env::var("MARMOT_INTEROP_DENSE_COMMITS").map_or(32, |value| value.parse::<usize>().unwrap())
        };
        let state_path = state;
        let mut branches = std::collections::BTreeMap::new();
        let mut ids = std::collections::BTreeSet::new();
        let mut commits_per_relay_second = std::collections::BTreeMap::<u64, usize>::new();
        let mut late_cohort = Vec::new();
        const FIRST_COHORT: usize = 50;
        const COMMITS_PER_BATCH: usize = 8;
        for index in 0..rows {
            // All commits share the same MLS source epoch. Spread their signed
            // relay timestamps so the 20-event inclusive backfill window can
            // expose the whole graph. Same-second saturation has its own test.
            if index % COMMITS_PER_BATCH == 0 {
                tokio::time::sleep(Duration::from_millis(1100)).await;
            }
            let native = marmot_worker_runtime::Session::open(&snapshot_key, snapshot_project, &author, &native_source).unwrap();
            assert_eq!(native.epoch(&second_group_id).unwrap(), epoch);
            let (commit, _) = native.qualification_evolve_membership(cgka_traits::SendIntent::SelfUpdate {
                group_id: second_group_id.clone(),
            }).await.unwrap();
            assert_eq!(native.epoch(&second_group_id).unwrap(), epoch + 1);
            let id = native_output_id(native.storage(), &commit);
            assert!(ids.insert(id.clone()), "duplicate native commit at {index}");
            if verify_yield {
                branches.insert(id.clone(), native.seal(&snapshot_key, snapshot_project).unwrap());
                if index >= FIRST_COHORT {
                    late_cohort.push((id, commit));
                    continue;
                }
            }
            let event = marmot_worker_runtime::Session::transport_json(&commit).unwrap();
            let created_at = event["created_at"].as_u64().unwrap();
            *commits_per_relay_second.entry(created_at).or_default() += 1;
            publish_value(&worker_dir, &relay.url, &scratch.0, &event);
        }
        let max_same_second = *commits_per_relay_second.values().max().unwrap();
        assert!(max_same_second <= COMMITS_PER_BATCH, "{commits_per_relay_second:?}");
        let deadline = Instant::now();
        let mut cycles = 0;
        let usage = || {
            let result = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":"fixture_deferred_usage"}}));
            (result["rows"].as_u64().unwrap(), result["bytes"].as_u64().unwrap())
        };
        let initial_usage = verify_yield.then(usage);
        let log = scratch.0.join("watchdog-wrangler.log");
        let mut offset = fs::metadata(&log).unwrap().len() as usize;
        let mut observed_yields = Vec::new();
        let mut restarted_at_yield = false;
        // Relay intake and native cutoff can each span several leases as later
        // commits enter the selected graph. Finish only after the actual work drains.
        for cycle in 0..ids.len() + 16 {
            if cycle == 1 && !verify_yield {
                stop_child(&mut worker.0);
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            }
            tokio::time::sleep(Duration::from_millis(350)).await;
            due();
            tick();
            let state = inspect();
            cycles += 1;
            if verify_yield {
                let lines = fs::read(&log).unwrap();
                let mut yielded = false;
                for line in String::from_utf8_lossy(&lines[offset..]).lines() {
                    if let Some(event) = fixture_recovery(line, "fixtureNativeYield") {
                        if event["qualificationNativeReplayGroup"] == second_group {
                            let epochs = &event["qualificationNativeReplayEpochs"];
                            assert_eq!(epochs[0], epochs[1], "native yield made a speculative epoch authoritative");
                            assert_eq!(event["nativeYieldProbes"], event["qualificationNativeReplayProbes"],
                                "operational yield diagnostics diverged from native fixture evidence");
                            observed_yields.push(event);
                            yielded = true;
                        }
                    }
                }
                offset = lines.len();
                if yielded && !restarted_at_yield {
                    let committed_epoch = &observed_yields.last().unwrap()["qualificationNativeReplayEpochs"][1];
                    assert_eq!(&state["epoch"], committed_epoch);
                    assert_eq!(Some(usage()), initial_usage);
                    stop_child(&mut worker.0);
                    worker = start_watchdog_workerd(&wrangler, config_path, state_path, port, &scratch.0);
                    offset = fs::metadata(&log).unwrap().len() as usize;
                    assert_eq!(&inspect()["epoch"], committed_epoch);
                    assert_eq!(Some(usage()), initial_usage);
                    restarted_at_yield = true;
                    continue;
                }
            }
            if state["replay"].is_null() && state["lifecycle"]["custody"] == false {
                if !late_cohort.is_empty() {
                    let late_owned = late_cohort.iter().map(|(id, _)| id).collect::<std::collections::BTreeSet<_>>();
                    if ids.iter().filter(|id| !late_owned.contains(id)).any(|id| row(id)["state"].is_null()) {
                        continue;
                    }
                    assert!(restarted_at_yield, "the first cohort completed without a cold native yield");
                    // The hosted workload reserves 15 candidates until the
                    // first 50 drain. Submit them through ordinary custody,
                    // within its 16-entry bound.
                    for (id, commit) in late_cohort.drain(..) {
                        assert!(row(&id)["state"].is_null());
                        assert_eq!(post(json!({"op":"ingest","message":commit}))["custody"], "retained");
                    }
                    assert_eq!(inspect()["lifecycle"]["custody"], true);
                } else if ids.iter().all(|id| !row(id)["state"].is_null()) {
                    break;
                }
            }
        }
        let mut counts = std::collections::BTreeMap::new();
        for id in &ids {
            let current = row(id);
            *counts.entry(current["state"].as_str().unwrap_or("absent").to_owned()).or_insert(0) += 1;
        }
        let (status, response) = post_status(json!({"op":"recover_replay"}));
        println!("phase3_dense_native_commit_graph {}", json!({"distinctCommits":ids.len(),
            "reportedStates":counts,"recoveryHttpStatus":status,"recovery":response,
            "maxCommitsPerRelaySecond":max_same_second,"cycles":cycles,"elapsedMs":deadline.elapsed().as_millis()}));
        assert_eq!(status, 200, "{response}");
        assert_eq!(serde_json::from_str::<Value>(&response).unwrap()["recovery"]["state"], "idle");
        assert_eq!(counts, std::collections::BTreeMap::from([
            ("ConvergenceDeferred".to_owned(), rows - 1), ("Processed".to_owned(), 1),
        ]));
        assert_eq!(inspect()["epoch"], epoch + 1);
        if verify_yield {
            assert!(restarted_at_yield, "the selected native replay never yielded");
            assert!(observed_yields.len() >= 2, "the native pass never resumed after the cold reopen");
            assert_eq!(Some(usage()), initial_usage);
            let winner = ids.iter().find(|id| row(id)["state"] == "Processed").unwrap();
            let branch = marmot_worker_runtime::Session::open(
                &snapshot_key, snapshot_project, &author, &branches[winner],
            ).unwrap();
            let follow = branch.send_chat("native-after-yield", &second_group_id, "native after cold yield").await.unwrap();
            let follow_id = native_output_id(branch.storage(), &follow);
            publish_value(&worker_dir, &relay.url, &scratch.0,
                &marmot_worker_runtime::Session::transport_json(&follow).unwrap());
            for _ in 0..8 {
                due();
                tick();
                if row(&follow_id)["state"] == "Processed" { break; }
            }
            assert_eq!(row(&follow_id)["state"], "Processed");
            let peak = |key| observed_yields.iter().filter_map(|row| row[key].as_u64()).max().unwrap();
            assert!(peak("qualificationNativeReplayProbes") > 1, "native warm slices must accumulate work after cold recovery");
            println!("phase3_native_execution_yield {}", json!({"yields":observed_yields.len(),
                "maximumAccumulatedProbes":peak("qualificationNativeReplayProbes"),
                "maximumReads":peak("reads"),"maximumReadBytes":peak("readBytes"),
                "maximumWrites":peak("writes"),"maximumWrittenBytes":peak("writtenBytes"),
                "coldRestart":true,"peerTraffic":true,"databaseBytes":inspect()["databaseBytes"],
                "cycles":cycles,"elapsedMs":deadline.elapsed().as_millis()}));

        }
        stop_child(&mut worker.0);
        return;
    }
    if scenario == Scenario::ContestedWitnesses {
        use cgka_traits::message::StoredMessagePayload;
        let charge_rival_input = std::env::var("MARMOT_INTEROP_REWIND_DEFERRED").as_deref() == Ok("1");
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"inspect"}}));
        let arrival = |id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_message_arrival","id":id,"payloadDigest":true}}));
        let ingress = |transport| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"ingest","transport":transport}}));
        let usage = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_deferred_usage"}}));
        due();
        tick();
        let epoch = inspect()["epoch"].as_u64().unwrap();
        let mut witnessed = Vec::new();
        for index in 0..65 {
            let text = format!("processed application witness {index}");
            let transport = second.send_chat(&text, &second_group_id, &text).await.unwrap();
            let id = native_output_id(second.storage(), &transport);
            let transport_id = marmot_worker_runtime::Session::message_id_hex(&transport);
            assert_eq!(ingress(transport)["chats"], json!([text]));
            let row = arrival(&id);
            assert_eq!(row["state"], "Processed", "{row}");
            witnessed.push((id, row));
            second.note_message_outcome(&text, "relay_accepted", &transport_id, &relay.url, &text, "").await.unwrap();
            second.storage().expire_operation_push(&text, marmot_worker_runtime::clock::unix_ms()).unwrap();
        }
        let operation = "contested-witness-watchdog-update";
        let prepared = post(json!({"op":"self_update","groupIdHex":second_group,"operationId":operation}));
        let (competing, _) = second.qualification_evolve_membership(cgka_traits::SendIntent::SelfUpdate {
            group_id: second_group_id.clone(),
        }).await.unwrap();
        assert_eq!(second.epoch(&second_group_id).unwrap(), epoch + 1);
        assert_ne!(prepared["messageEventId"], marmot_worker_runtime::Session::message_id_hex(&competing));
        let competing_id = native_output_id(second.storage(), &competing);
        assert_eq!(post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
            "role":"message","outcome":"relay_accepted","eventId":prepared["messageEventId"],
            "attemptId":operation,"relay":relay.url
        }}))["phase"], "relay_accepted");
        assert_eq!(inspect()["epoch"], epoch + 1);
        let rival_witness = if charge_rival_input {
            let input = second.send_chat("retained-rival-witness", &second_group_id,
                "signed under the rival before its commit arrives").await.unwrap();
            let canonical_id = native_output_id(second.storage(), &input);
            let transport_id = marmot_worker_runtime::Session::message_id_hex(&input);
            let bytes = StoredMessagePayload::raw_transport(input.clone()).encode().unwrap().len();
            assert_eq!(post(json!({"op":"ingest","message":input}))["custody"], "retained");
            for _ in 0..8 {
                due();
                tick();
                if arrival(&transport_id)["state"] == "PeelDeferred" { break; }
            }
            let raw = arrival(&transport_id);
            assert_eq!(raw["state"], "PeelDeferred", "{raw}");
            assert!(raw["ordinal"].is_u64(), "{raw}");
            assert_eq!(usage()["rows"], 1);
            assert_eq!(usage()["bytes"], bytes);
            Some((canonical_id, transport_id, bytes, raw))
        } else { None };
        let watch_commit = serde_json::from_value(prepared["message"].clone()).unwrap();
        second.ingest(watch_commit).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await;
        for _ in 0..16 {
            if !matches!(second.advance_scoped_convergence(&second_group_id).await.unwrap(),
                marmot_worker_runtime::ConvergenceStep::Continue) { break; }
        }
        let publish_competing = || publish_value(&worker_dir, &relay.url, &scratch.0,
            &marmot_worker_runtime::Session::transport_json(&competing).unwrap());
        if rival_witness.is_none() {
            publish_competing();
            due();
            tick();
        }
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        if let Some((_, transport_id, bytes, raw)) = &rival_witness {
            assert_eq!(usage()["rows"], 1);
            assert_eq!(usage()["bytes"], *bytes);
            let reopened_input = arrival(transport_id);
            assert_eq!(reopened_input["ordinal"], raw["ordinal"]);
            assert_eq!(reopened_input["payloadDigest"], raw["payloadDigest"]);
            publish_competing();
        }
        let text = "native traffic after both competing commits";
        let native_follow_up = second.send_chat("contested-native-follow-up", &second_group_id, text).await.unwrap();
        let follow_up = native_output_id(second.storage(), &native_follow_up);
        publish_value(&worker_dir, &relay.url, &scratch.0,
            &marmot_worker_runtime::Session::transport_json(&native_follow_up).unwrap());
        let independent = "independent conversation while the fork is outstanding";
        let other_chat = orders.send_chat(&group_id, independent).await.unwrap();
        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"ingest","transport":other_chat}}))["chats"], json!([independent]));
        let chosen = |row: &Value| matches!(row["state"].as_str(), Some("Processed" | "ConvergenceDeferred" | "Failed"));
        for _ in 0..8 {
            // The native reducer waits for the commit cutoff before it scores a newly observed branch.
            tokio::time::sleep(Duration::from_millis(350)).await;
            due();
            tick();
            if chosen(&arrival(&competing_id)) && arrival(&follow_up)["state"] == "Processed" { break; }
        }
        let after = inspect();
        let competing_row = arrival(&competing_id);
        let successor = arrival(&follow_up);
        let diagnostic = if chosen(&competing_row) && successor["state"] == "Processed" {
            None
        } else {
            Some(post_status(json!({"op":"recover_replay"})))
        };
        assert_eq!(after["epoch"], second.epoch(&second_group_id).unwrap());
        assert_eq!(successor["state"], "Processed", "recovery={diagnostic:?}; competing={competing_row}; {after}");
        assert!(chosen(&competing_row), "competing commit lacks canonical disposition: {competing_row}; {after}");
        if let Some((canonical_id, _, bytes, raw)) = rival_witness {
            assert_eq!(competing_row["state"], "Processed", "rival did not replace the incumbent: {competing_row}");
            assert_eq!(arrival(&canonical_id)["state"], "Processed");
            assert_eq!(usage()["rows"], 0);
            assert_eq!(usage()["bytes"], 0);
            println!("phase3_charged_rival_rewind {}", json!({"encodedBytes":bytes,"initialOrdinal":raw["ordinal"],
                "coldRestart":true,"rivalProcessed":true,"postRewindRows":0,"postRewindBytes":0}));
        }
        for (id, original) in witnessed {
            let durable = arrival(&id);
            assert_eq!(durable["ordinal"], original["ordinal"]);
            assert_eq!(durable["payloadDigest"], original["payloadDigest"]);
        }
        println!("phase3_contested_native_witnesses {}", json!({"witnesses":65,"epoch":after["epoch"],"restart":true,
            "competingDisposition":competing_row["state"],"retainedAnchors":after["snapshots"]}));
        stop_child(&mut worker.0);
        return;
    }
    if matches!(scenario, Scenario::MatchingWelcomes | Scenario::MatchingWelcomesAuto | Scenario::LargeTypedImages) {
        let autonomous = scenario == Scenario::MatchingWelcomesAuto;
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"inspect"}}));
        let artifact = |id: &Value, transport| post(json!({
            "op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"fixture_message_arrival","id":id,"inspectWelcome":true,"includeWelcomeTransport":transport}
        }));
        due();
        tick();
        let epoch = inspect()["epoch"].as_u64().unwrap();
        let mut recipients = Vec::new();
        let mut packages = Vec::new();
        let count = std::env::var("MARMOT_INTEROP_MATCHING_WELCOMES").map_or(32, |value| value.parse::<usize>().unwrap());
        for _ in 0..count {
            let recipient = OfficialRecipient::generate().unwrap();
            packages.push(signed_qualification_package(&recipient).await);
            recipients.push(recipient);
        }
        let operation = "qualification-promote-matching-welcomes";
        let preparation = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":operation,
            "message":{"action":"fixture_stage_native_invite","packages":packages}}));
        let ids = preparation["welcomes"].as_array().unwrap();
        assert_eq!(ids.len(), count);
        assert_eq!(inspect()["epoch"], epoch);
        let staged = ids.iter().map(|id| artifact(id, false)).collect::<Vec<_>>();
        let encoded_bytes = staged.iter().map(|row| row["welcome"]["encodedBytes"].as_u64().unwrap()).sum::<u64>();
        assert!(encoded_bytes > 512 * 1024);
        for (row, package) in staged.iter().zip(&packages) {
            assert_eq!(row["state"], "Sent");
            assert_eq!(row["welcome"]["staged"], true);
            assert_eq!(row["welcome"]["origin"], preparation["messageEventId"]);
            assert_eq!(row["welcome"]["packageEvent"], package["id"]);
            assert!(row["welcome"]["devicePackage"].is_string());
            assert!(!row["welcome"]["deliveryDeadline"].is_null());
        }
        publish_value(&worker_dir, &relay.url, &scratch.0, &preparation["message"]);
        let started = Instant::now();
        let (receipt_cycles, pages, peak_validation_bytes, commit_trace) = if autonomous {
            let (status, reply) = post_status(json!({"op":"phase2a_receipt","operationId":operation,
                "fixtureDropStagedReceipt":true,"message":{"role":"message","outcome":"relay_accepted",
                "eventId":preparation["messageEventId"],"attemptId":operation,"relay":relay.url}}));
            assert_eq!(status, 503, "{reply}");
            assert_eq!(inspect()["epoch"], epoch);
            assert_eq!(artifact(&ids[0], false), staged[0]);
            worker_json(&format!("{}/control", relay.http), Some(&json!({"forgetIds":[preparation["messageEventId"]]})));
            assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[preparation["messageEventId"]]})).is_empty());
            stop_child(&mut worker.0);
            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            let retry = post(json!({"op":"self_update","groupIdHex":group,"operationId":operation}));
            assert_eq!(retry["message"], preparation["message"]);
            let independent = "independent chat while the matching receipt awaits recovery";
            let other_chat = second.send_chat("independent-during-owned-matching-receipt", &second_group_id, independent).await.unwrap();
            assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":"ingest","transport":other_chat}}))["chats"], json!([independent]));
            let mut cycles = 0;
            for _ in 0..10 {
                due();
                tick();
                cycles += 1;
                if inspect()["epoch"] == epoch + 1 { break; }
            }
            assert_eq!(inspect()["epoch"], epoch + 1);
            let attempt = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":operation,
                "message":{"action":"fixture_publication_attempt","attemptId":operation}}));
            assert_eq!(attempt, json!({"event":preparation["messageEventId"],"destination":relay.url,"phase":"relay_accepted"}));
            (cycles, Value::Null, Value::Null, Value::Null)
        } else {
            let mut receipt = json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":operation,
                "message":{"action":"ack","eventId":preparation["messageEventId"],"attemptId":operation,"relay":relay.url}});
            let first = post(receipt.clone());
            assert_eq!(first["selectorPending"], true);
            receipt["message"]["selectorContinuation"] = first["selectorContinuation"].clone();
            stop_child(&mut worker.0);
            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            let retry = post(json!({"op":"self_update","groupIdHex":group,"operationId":operation}));
            assert_eq!(retry["message"], preparation["message"]);
            let independent = "independent chat while matching Welcomes await confirmation";
            let other_chat = second.send_chat("independent-during-matching-welcomes", &second_group_id, independent).await.unwrap();
            assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":"ingest","transport":other_chat}}))["chats"], json!([independent]));
            let mut pages = 1;
            let mut rollback = false;
            let mut peak_validation_bytes = first["selectorTrace"]["payloadRead"].as_u64().unwrap();
            for _ in 0..96 {
                let mut abort = receipt.clone();
                abort["fault"] = json!("before_head");
                let (status, reply) = post_status(abort);
                if status == 400 && reply.contains("crash_injected:before_head") {
                    assert_eq!(inspect()["epoch"], epoch);
                    assert_eq!(artifact(&ids[0], false), staged[0]);
                    rollback = true;
                    break;
                }
                assert_eq!(status, 200, "{reply}");
                let progress: Value = serde_json::from_str(&reply).unwrap();
                assert_eq!(progress["selectorPending"], true, "{progress}");
                receipt["message"]["selectorContinuation"] = progress["selectorContinuation"].clone();
                peak_validation_bytes = peak_validation_bytes.max(progress["selectorTrace"]["payloadRead"].as_u64().unwrap());
                pages += 1;
            }
            assert!(rollback);
            let confirmed = post(receipt);
            assert_eq!(confirmed["phase"], "relay_accepted", "{confirmed}");
            assert_eq!(inspect()["epoch"], epoch + 1);
            assert_eq!(inspect()["lifecycle"]["supersession"], true);
            (0, json!(pages), json!(peak_validation_bytes), confirmed["trace"].clone())
        };
        let assert_promoted = |id: &Value, original: &Value| {
            let promoted = artifact(id, false);
            assert_eq!(promoted["ordinal"], original["ordinal"]);
            assert_eq!(promoted["state"], "Sent");
            assert_eq!(promoted["welcome"]["staged"], false);
            for key in ["event", "origin", "signedDigest", "devicePackage", "packageEvent", "deliveryDeadline"] {
                assert_eq!(promoted["welcome"][key], original["welcome"][key], "{key}");
            }
        };
        for (id, original) in ids.iter().zip(&staged) {
            assert_promoted(id, original);
        }
        let received = artifact(&ids[0], true);
        let native_welcome = serde_json::from_value(received["welcome"]["transport"].clone()).unwrap();
        assert_eq!(recipients[0].join_welcome(native_welcome).await.unwrap(), group_id);
        assert_eq!(recipients[0].epoch(&group_id).unwrap(), epoch + 1);
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        let mut cycles = 0;
        for _ in 0..10 {
            if inspect()["lifecycle"]["supersession"] == false { break; }
            due();
            tick();
            cycles += 1;
        }
        assert_eq!(inspect()["lifecycle"]["supersession"], false);
        for (id, original) in ids.iter().zip(&staged) {
            assert_promoted(id, original);
        }
        if scenario == Scenario::LargeTypedImages {
            let name = "watchdog-full-after-65-native-invites";
            let image = |action| json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":action,"image":name,"partitioned":true}});
            let visible = || inspect()["snapshots"].as_array().unwrap().iter().any(|entry| entry == name);
            let before_capture = inspect()["databaseBytes"].clone();
            assert_eq!(post(image("capture_full"))["capturePending"], true);
            for _ in 0..8 {
                due();
                tick();
                if visible() { break; }
            }
            let diagnostic = if visible() { None } else { Some(post_status(json!({"op":"recover_replay"}))) };
            assert!(visible(), "selected 65-member image failed: {diagnostic:?}");
            let after_capture = inspect()["databaseBytes"].clone();
            let path = scratch.0.join("watchdog-wrangler.log");
            let offset = fs::metadata(&path).unwrap().len() as usize;
            assert_eq!(post(image("restore_full"))["restorePending"], true);
            for _ in 0..8 {
                due();
                tick();
                if inspect()["lifecycle"]["imageRestore"] == false { break; }
            }
            let log = fs::read(&path).unwrap();
            let diagnostics = String::from_utf8_lossy(&log[offset..]);
            assert!(diagnostics.contains("fixtureImageAuthoritySwitched"), "{}", diagnostics.lines()
                .filter(|line| line.contains("marmot_recovery_cycle")).collect::<Vec<_>>().join("\n"));
            assert_eq!(inspect()["epoch"], epoch + 1);
            let after_restore = inspect()["databaseBytes"].clone();
            for (id, original) in ids.iter().zip(&staged) {
                assert_promoted(id, original);
            }
            let text = "native traffic after restoring the 65-member image";
            let input = recipients[0].send_chat(&group_id, text).await.unwrap();
            assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"ingest","transport":input}}))["chats"], json!([text]));
            println!("phase3_large_typed_image {}", json!({"invitedPeers":ids.len(),"beforeCaptureBytes":before_capture,
                "afterCaptureBytes":after_capture,"afterRestoreBytes":after_restore,
                "authoritySwitched":true,"nativePeer":true}));
        }
        println!("phase3_matching_origin_welcomes {}", json!({"welcomes":ids.len(),"encodedBytes":encoded_bytes,
            "validationPages":pages,"maximumValidationReadBytes":peak_validation_bytes,
            "commitTrace":commit_trace,"receiptCycles":receipt_cycles,"cycles":cycles,"elapsedWithTestRestartsMs":started.elapsed().as_millis(),
            "databaseBytes":inspect()["databaseBytes"],"nativeJoin":true,"exactArtifactFields":true,
            "independentIngress":true,"autonomousAfterLostReceipt":autonomous}));
        stop_child(&mut worker.0);
        return;
    }
    if matches!(scenario, Scenario::StagedWelcomeTransition | Scenario::StagedWelcomeAutonomous) {
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"inspect"}}));
        let arrival = |id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_message_arrival","id":id,"payloadDigest":true}}));
        let seed = |row: &cgka_traits::message::MessageRecord| post(json!({
            "op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_staged_welcome","record":row}
        }));
        due();
        tick();
        let before_epoch = inspect()["epoch"].as_u64().unwrap();
        let mut artifacts = Vec::new();
        let mut encoded_bytes = 0;
        // Model legacy artifacts left at the same source epoch, using
        // exact signed rows produced by genuine native Add operations.
        for start in (0..129).step_by(8) {
            let mut packages = Vec::new();
            for _ in start..(start + 8).min(129) {
                let peer = OfficialRecipient::generate().unwrap();
                let event = signed_qualification_package(&peer).await;
                packages.push(marmot_worker_runtime::Session::key_package_from_relay_event(
                    &event, &peer.public_key_hex(),
                ).unwrap());
            }
            for row in second.qualification_cancelled_invite(&second_group_id, packages).await.unwrap() {
                encoded_bytes += row.payload.len();
                assert_eq!(seed(&row)["inserted"], true);
                let id = hex::encode(row.id.as_slice());
                let original = arrival(&id);
                assert_eq!(original["state"], "Sent");
                artifacts.push((row, id, original));
            }
        }
        assert_eq!(artifacts.len(), 129);
        assert!(encoded_bytes > 512 * 1024);
        let operation = "large-staged-native-confirm";
        let prepared = post(json!({"op":"self_update","groupIdHex":second_group,"operationId":operation}));
        let request = json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,"operationId":operation,
            "message":{"action":"ack","eventId":prepared["messageEventId"],"attemptId":operation,"relay":relay.url}});
        if scenario == Scenario::StagedWelcomeAutonomous {
            let started = Instant::now();
            publish_value(&worker_dir, &relay.url, &scratch.0, &prepared["message"]);
            let (status, reply) = post_status(json!({"op":"phase2a_receipt","operationId":operation,
                "fixtureDropStagedReceipt":true,"message":{"role":"message","outcome":"relay_accepted",
                "eventId":prepared["messageEventId"],"attemptId":operation,"relay":relay.url}}));
            assert_eq!(status, 503, "{reply}");
            assert_eq!(inspect()["epoch"], before_epoch);
            assert_eq!(arrival(&artifacts[0].1), artifacts[0].2);
            let competing_attempt = "same-event-later-attempt";
            let owned_revision = inspect()["revision"].clone();
            let competing = post(json!({"op":"phase2a_receipt","operationId":operation,
                "message":{"role":"message","outcome":"relay_accepted","eventId":prepared["messageEventId"],
                "attemptId":competing_attempt,"relay":relay.url}}));
            assert_eq!(competing["phase"], "completion_unknown", "{competing}");
            assert_eq!(inspect()["revision"], owned_revision);
            worker_json(&format!("{}/control", relay.http), Some(&json!({"forgetIds":[prepared["messageEventId"]]})));
            assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[prepared["messageEventId"]]})).is_empty());
            stop_child(&mut worker.0);
            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            let retry = post(json!({"op":"self_update","groupIdHex":second_group,"operationId":operation}));
            assert_eq!(retry["message"], prepared["message"]);
            let independent = orders.send_chat(&group_id, "independent chat while the receipt is durably owned").await.unwrap();
            let independent = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"ingest","transport":independent}}));
            assert_eq!(independent["chats"], json!(["independent chat while the receipt is durably owned"]));
            let mut cycles = 0;
            for _ in 0..10 {
                due();
                tick();
                cycles += 1;
                let progress = inspect();
                if progress["epoch"] == before_epoch + 1 && progress["lifecycle"]["supersession"] == false {
                    break;
                }
            }
            assert_eq!(inspect()["epoch"], before_epoch + 1);
            assert_eq!(inspect()["lifecycle"]["supersession"], false);
            let attempt = |id| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,"operationId":operation,
                "message":{"action":"fixture_publication_attempt","attemptId":id}}));
            assert_eq!(attempt(operation), json!({"event":prepared["messageEventId"],"destination":relay.url,"phase":"relay_accepted"}));
            assert!(attempt(competing_attempt).is_null());
            for (_, id, original) in &artifacts {
                let retired = arrival(id);
                assert_eq!(retired["state"], "Failed");
                assert_eq!(retired["ordinal"], original["ordinal"]);
                assert_eq!(retired["payloadDigest"], original["payloadDigest"]);
            }
            let native_commit = serde_json::from_value(prepared["message"].clone()).unwrap();
            second.ingest(native_commit).await.unwrap();
            tokio::time::sleep(Duration::from_millis(1100)).await;
            let chat = second.send_chat("after-owned-staged-receipt", &second_group_id,
                "native chat after the owned receipt settled").await.unwrap();
            assert_eq!(second.epoch(&second_group_id).unwrap(), before_epoch + 1);
            assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":"ingest","transport":chat}}))["chats"],
                json!(["native chat after the owned receipt settled"]));
            println!("phase3_staged_receipt_autonomous {}", json!({
                "stagedWelcomes":artifacts.len(),"encodedBytes":encoded_bytes,"cycles":cycles,
                "elapsedWithTestRestartMs":started.elapsed().as_millis(),"databaseBytes":inspect()["databaseBytes"],
                "lostReceiptResponse":true,"relayInputAvailable":false,"exactAttempt":true,
                "exactSignedRetry":true,"nativePeer":true,"independentConversation":true
            }));
            stop_child(&mut worker.0);
            return;
        }
        let initial = inspect()["revision"].clone();
        let first = post(request.clone());
        assert_eq!(first["selectorPending"], true);
        assert_eq!(inspect()["revision"], initial);
        assert_eq!(arrival(&artifacts[0].1), artifacts[0].2);

        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        let retry = post(json!({"op":"self_update","groupIdHex":second_group,"operationId":operation}));
        assert_eq!(retry["message"], prepared["message"]);
        let unrelated = orders.send_chat(&group_id, "independent while staged Welcome proof is pending").await.unwrap();
        let result = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"ingest","transport":unrelated}}));
        assert_eq!(result["chats"], json!(["independent while staged Welcome proof is pending"]));

        let mut proof = first;
        let mut pages = 1;
        let mut rolled_back = false;
        let mut maximum_read_bytes = proof["selectorTrace"]["payloadRead"].as_u64().unwrap();
        for _ in 0..96 {
            let mut attempt = request.clone();
            attempt["message"]["selectorContinuation"] = proof["selectorContinuation"].clone();
            attempt["fault"] = json!("before_head");
            let (status, body) = post_status(attempt);
            if status == 400 && body.contains("crash_injected:before_head") {
                rolled_back = true;
                break;
            }
            assert_eq!(status, 200, "{body}");
            proof = serde_json::from_str::<Value>(&body).unwrap();
            assert_eq!(proof["selectorPending"], true, "{proof}");
            maximum_read_bytes = maximum_read_bytes.max(proof["selectorTrace"]["payloadRead"].as_u64().unwrap());
            pages += 1;
        }
        assert!(rolled_back, "validation must reach the final commit");
        assert_eq!(inspect()["epoch"], before_epoch);
        assert_eq!(arrival(&artifacts[0].1), artifacts[0].2);
        let mut final_receipt = request;
        final_receipt["message"]["selectorContinuation"] = proof["selectorContinuation"].clone();
        let receipt = post(final_receipt);
        assert_eq!(receipt["phase"], "relay_accepted", "{receipt}");
        assert_eq!(inspect()["epoch"], before_epoch + 1);
        assert_eq!(inspect()["lifecycle"]["supersession"], true);
        for (_, id, original) in &artifacts {
            let retired = arrival(id);
            assert_eq!(retired["state"], "Failed");
            assert_eq!(retired["ordinal"], original["ordinal"]);
            assert_eq!(retired["payloadDigest"], original["payloadDigest"]);
        }
        let materialization_started = Instant::now();
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        let mut cycles = 0;
        for _ in 0..10 {
            if inspect()["lifecycle"]["supersession"] == false { break; }
            due();
            tick();
            cycles += 1;
        }
        assert_eq!(inspect()["lifecycle"]["supersession"], false);
        for (_, id, original) in &artifacts {
            let retired = arrival(id);
            assert_eq!(retired["state"], "Failed");
            assert_eq!(retired["ordinal"], original["ordinal"]);
            assert_eq!(retired["payloadDigest"], original["payloadDigest"]);
        }
        let native_commit = serde_json::from_value(prepared["message"].clone()).unwrap();
        second.ingest(native_commit).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let native_chat = second.send_chat("after-staged-retirement", &second_group_id,
            "peer chat on the epoch selected by the large receipt").await.unwrap();
        assert_eq!(second.epoch(&second_group_id).unwrap(), before_epoch + 1);
        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"ingest","transport":native_chat}}))["chats"],
            json!(["peer chat on the epoch selected by the large receipt"]));
        println!("phase3_large_staged_retirement {}", json!({
            "stagedWelcomes":artifacts.len(),"encodedBytes":encoded_bytes,"validationPages":pages,
            "maximumValidationReadBytes":maximum_read_bytes,"finalCommitTrace":receipt["trace"],
            "retirementCycles":cycles,"elapsedWithTestRestartMs":materialization_started.elapsed().as_millis(),
            "databaseBytes":inspect()["databaseBytes"],"nativePeerEpoch":true,"originalPayloadsAndOrdinals":true
        }));
        stop_child(&mut worker.0);
        return;
    }
    if scenario == Scenario::StagedWelcomeSearch {
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        due();
        tick();
        let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"inspect"}}));
        let epoch = inspect()["epoch"].as_u64().unwrap();
        for index in 0..65 {
            let operation = format!("welcome-search-after-sent-{index}");
            let prepared = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "operationId":operation,"text":"genuine same-epoch outbound application","message":{"action":"chat"}}));
            let settled = post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
                "role":"message","outcome":"relay_accepted","eventId":prepared["messageEventId"],
                "attemptId":operation,"relay":relay.url}}));
            assert_eq!(settled["phase"], "relay_accepted");
            let now = marmot_worker_runtime::clock::unix_ms() + 910_000;
            post(json!({"op":"phase2a_settle_due","message":{"nowMs":now}}));
            assert_eq!(orders.ingest(serde_json::from_value(prepared["message"].clone()).unwrap()).await.unwrap(),
                ["genuine same-epoch outbound application"]);
        }
        assert_eq!(inspect()["epoch"], epoch);
        let operation = "welcome-search-native-confirm";
        let update = post(json!({"op":"self_update","groupIdHex":group,"operationId":operation}));
        let receipt = json!({"op":"phase2a_receipt","operationId":operation,"message":{
            "role":"message","outcome":"relay_accepted","eventId":update["messageEventId"],
            "attemptId":operation,"relay":relay.url}});
        let before = inspect();
        if std::env::var("MARMOT_INTEROP_REPRO_STAGED_SEARCH").as_deref() == Ok("1") {
            let (status, error) = post_status(receipt);
            assert_eq!(status, 400, "{error}");
            assert!(error.contains("complete MDK selector exceeds its operation envelope"), "{error}");
            assert_eq!(inspect()["revision"], before["revision"]);
            stop_child(&mut worker.0);
            return;
        }
        let mut fault = receipt.clone();
        fault["fault"] = json!("before_head");
        let (status, error) = post_status(fault);
        assert_eq!(status, 400, "{error}");
        assert!(error.contains("crash_injected:before_head"), "{error}");
        assert_eq!(inspect()["revision"], before["revision"]);
        let committed = post(receipt);
        assert_eq!(committed["phase"], "relay_accepted");
        assert_eq!(inspect()["epoch"], epoch + 1);
        orders.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
        orders.settle(&group_id).await.unwrap();
        assert_eq!(orders.epoch(&group_id).unwrap(), epoch + 1);
        let trace = &committed["trace"];
        assert!(trace["selectedMessageReads"].as_u64().unwrap() < 16, "{trace}");
        println!("phase3_staged_search_scoped {}", json!({"sentChats":65,"canonicalEpoch":epoch + 1,
            "nativePeerEpoch":true,"rollback":true,"selectedMessageReads":trace["selectedMessageReads"],
            "sealedBytesRead":trace["payloadRead"]}));
        stop_child(&mut worker.0);
        return;
    }
    if matches!(scenario, Scenario::DeferredQuota | Scenario::DeferredRemoval | Scenario::FullDeferred) {
        use cgka_traits::{MemberId, SendIntent, message::StoredMessagePayload};
        let usage = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_deferred_usage"}}));
        let arrival = |id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_message_arrival","id":id,"payloadDigest":true}}));
        let removing = scenario == Scenario::DeferredRemoval;
        let intent = if removing {
            SendIntent::RemoveMembers {
                group_id: second_group_id.clone(),
                members: vec![MemberId::new(hex::decode(account_identity).unwrap())],
            }
        } else {
            SendIntent::SelfUpdate { group_id: second_group_id.clone() }
        };
        let (future_commit, _) = second.qualification_evolve_membership(intent).await.unwrap();
        let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"inspect"}}));
        let state_image = |action| json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":action,"image":"deferred-quota-source-state"}});
        if !removing {
            assert_eq!(post(state_image("capture_state"))["captured"], true);
        }
        let full_image = |action, partitioned| json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":action,"image":if partitioned {"watchdog-full-before-deferred"} else {"inline-before-deferred"},"partitioned":partitioned}});
        if scenario == Scenario::FullDeferred {
            query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
            tick();
            assert_eq!(post(full_image("capture_full", false))["captured"], true);
            assert_eq!(post(full_image("capture_full", true))["capturePending"], true);
            query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
            tick();
            assert!(inspect()["snapshots"].as_array().unwrap().iter().any(|name| name == "watchdog-full-before-deferred"));
        }
        let mut original_ordinals = Vec::new();
        let rows = std::env::var("MARMOT_INTEROP_DEFERRED_ROWS")
            .map_or(12, |value| value.parse::<usize>().unwrap());
        let mut bytes = 0usize;
        let mut last_request = None;
        let mut maximum_deferred_metadata_bytes = 0;
        for index in 0..rows {
            let operation = format!("deferred-quota-{index}");
            let input = if removing {
                // The native reducer can send a new commit after the bound
                // recipient leaves. The Watchdog chat helper requires that recipient.
                let (commit, _) = second.qualification_evolve_membership(SendIntent::SelfUpdate {
                    group_id: second_group_id.clone(),
                }).await.unwrap();
                commit
            } else {
                second.send_chat(&operation, &second_group_id,
                    &format!("signed before receiving epoch update {index}")).await.unwrap()
            };
            let id = marmot_worker_runtime::Session::message_id_hex(&input);
            let incoming_bytes = StoredMessagePayload::raw_transport(input.clone()).encode().unwrap().len();
            let request = json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":"ingest","transport":input,"deferProjection":true,"verifyReplayInput":true}});
            if index + 1 == rows {
                let mut interrupted = request.clone();
                interrupted["fault"] = json!("before_head");
                assert_eq!(post_status(interrupted).0, 400);
                assert_eq!(usage()["bytes"], bytes);
                assert!(arrival(&id)["state"].is_null());
                stop_child(&mut worker.0);
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            }
            let result = post(request.clone());
            assert_eq!(result["retainedRaw"], true);
            maximum_deferred_metadata_bytes = maximum_deferred_metadata_bytes.max(
                result["trace"]["readBytesByFamily"]["retained_live_deferred"].as_u64().unwrap_or(0));
            let stored = arrival(&id);
            assert_eq!(stored["state"], "PeelDeferred");
            assert_eq!(stored["hasDeferredPeel"], true);
            original_ordinals.push((id.clone(), stored["ordinal"].as_u64().unwrap(), stored["payloadDigest"].clone()));
            bytes += incoming_bytes;
            let retained = usage();
            assert_eq!(retained["bytes"], bytes, "{retained}");
            assert_eq!(retained["rows"], index + 1, "{retained}");
            assert!(retained["trace"]["readsByFamily"]["retained_live_deferred"].is_null(), "{retained}");
            last_request = Some(request);
            if !removing {
                second.note_message_outcome(&operation, "relay_accepted", &id, &relay.url, &operation, "").await.unwrap();
                second.storage().expire_operation_push(&operation, marmot_worker_runtime::clock::unix_ms()).unwrap();
            }
        }
        post(last_request.unwrap());
        assert_eq!(usage()["bytes"], bytes);
        if scenario == Scenario::FullDeferred {
            let before = inspect()["revision"].clone();
            for partitioned in [false, true] {
                let (code, response) = post_status(full_image("restore_full", partitioned));
                assert_eq!(code, 400, "partitioned={partitioned}: {response}");
                assert!(response.contains("settled group ownership"), "{response}");
                assert_eq!(inspect()["revision"], before);
                assert_eq!(usage()["bytes"], bytes);
            }
        }
        if !removing {
            let before = inspect();
            let mut abort = state_image("restore");
            abort["fault"] = json!("before_head");
            let (code, reply) = post_status(abort);
            assert_eq!(code, 400, "{reply}");
            assert!(reply.contains("crash_injected:before_head"), "{reply}");
            assert_eq!(inspect()["revision"], before["revision"]);
            assert_eq!(usage()["rows"], rows);
            assert_eq!(usage()["bytes"], bytes);
            assert_eq!(post(state_image("restore"))["restored"], true);
            assert_eq!(inspect()["epoch"], before["epoch"]);
            stop_child(&mut worker.0);
            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            assert_eq!(usage()["rows"], rows);
            assert_eq!(usage()["bytes"], bytes);
            for (id, ordinal, payload_digest) in &original_ordinals {
                let retained = arrival(id);
                assert_eq!(retained["state"], "PeelDeferred");
                assert_eq!(retained["ordinal"], *ordinal);
                assert_eq!(retained["payloadDigest"], *payload_digest);
                assert_eq!(retained["hasDeferredPeel"], true);
            }
            println!("phase3_state_image_preserved_deferred_quota {}", json!({"rows":rows,"encodedBytes":bytes,
                "epoch":before["epoch"],"rollback":true,"originalOrdinals":true,"coldRestart":true}));
        }
        if removing {
            let before = inspect()["revision"].clone();
            let fault = json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "fault":"before_head","message":{"action":"ingest","transport":future_commit}});
            let (code, reply) = post_status(fault);
            assert_eq!(code, 400, "{reply}");
            assert!(reply.contains("crash_injected:before_head"), "{reply}");
            assert_eq!(inspect()["revision"], before);
            assert_eq!(inspect()["lifecycle"]["removed"], false);
            assert_eq!(usage()["bytes"], bytes);
            stop_child(&mut worker.0);
            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        }
        let prove_pending_cutover = removing && rows > 128;
        publish_value(&worker_dir, &relay.url, &scratch.0,
            &marmot_worker_runtime::Session::transport_json(&future_commit).unwrap());
        let mut scheduler_cycles = 0;
        for _ in 0..8 {
            query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
            tick();
            scheduler_cycles += 1;
            if usage()["rows"] == 0 { break; }
        }
        if prove_pending_cutover {
            assert_eq!(inspect()["lifecycle"]["supersession"], true);
        }
        assert_eq!(usage()["bytes"], 0, "native transition did not release deferred bytes");
        if scenario == Scenario::FullDeferred {
            let cycle = || {
                query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
                tick();
            };
            cycle();
            let epoch = inspect()["epoch"].clone();
            let before = inspect()["revision"].clone();
            let (code, response) = post_status(full_image("restore_full", true));
            assert_eq!(code, 400, "{response}");
            assert!(response.contains("predates the committed epoch floor"), "{response}");
            assert_eq!(inspect()["revision"], before);
            let settled = |action| json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":action,"image":"watchdog-full-after-deferred","partitioned":true}});
            assert_eq!(post(settled("capture_full"))["capturePending"], true);
            cycle();
            assert_eq!(inspect()["lifecycle"]["imageCapture"], false);
            let image_log = scratch.0.join("watchdog-wrangler.log");
            let before_switch = fs::metadata(&image_log).unwrap().len() as usize;
            assert_eq!(post(settled("restore_full"))["restorePending"], true);
            cycle();
            assert_eq!(inspect()["lifecycle"]["imageRestore"], false);
            let image_log = fs::read(image_log).unwrap();
            assert!(String::from_utf8_lossy(&image_log[before_switch..]).contains("fixtureImageAuthoritySwitched"));
            assert_eq!(inspect()["epoch"], epoch);
            assert_eq!(usage()["rows"], 0);
            let text = "native traffic after settled full image restoration";
            let input = second.send_chat("after-full-deferred", &second_group_id, text).await.unwrap();
            assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":"ingest","transport":input}}))["chats"], json!([text]));
            println!("phase3_full_image_deferred_fence {}", json!({"rows":rows,"encodedBytes":bytes,
                "belowFloorRefused":true,"settledRestore":true,"nativePeer":true}));
        }
        if removing {
            assert_eq!(inspect()["lifecycle"]["removed"], true);
            let assert_retired_rows = || {
                for (id, ordinal, payload_digest) in &original_ordinals {
                    let durable = arrival(id);
                    assert_eq!(durable["ordinal"], *ordinal);
                    assert_eq!(durable["payloadDigest"], *payload_digest);
                    assert_eq!(durable["state"], "Failed", "native removal must retire the original row");
                    assert_eq!(durable["hasDeferredPeel"], false);
                }
            };
            assert_retired_rows();
            let queued_rejoin = if prove_pending_cutover
                && std::env::var("MARMOT_INTEROP_REJOIN_DURING_RETIREMENT").as_deref() == Ok("1")
            {
                let package_event = post(json!({"op":"key_package"}));
                let package = marmot_worker_runtime::Session::key_package_from_relay_event(
                    &package_event["event"], account_identity,
                ).unwrap();
                let (_, mut welcomes) = second.qualification_evolve_membership(SendIntent::Invite {
                    group_id: second_group_id.clone(), key_packages: vec![package], initial_admins: Vec::new(),
                }).await.unwrap();
                let welcome = welcomes.pop().unwrap();
                let welcome_id = marmot_worker_runtime::Session::message_id_hex(&welcome);
                let removed_epoch = inspect()["epoch"].clone();
                assert_eq!(post(json!({"op":"ingest","message":welcome}))["custody"], "retained");
                assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[welcome_id]})).is_empty());
                assert_eq!(inspect()["epoch"], removed_epoch);
                assert_eq!(inspect()["lifecycle"]["supersession"], true);
                let independent = orders.send_chat(&group_id, "independent ingress before terminal cleanup").await.unwrap();
                assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                    "message":{"action":"ingest","transport":independent}}))["chats"],
                    json!(["independent ingress before terminal cleanup"]));
                Some((welcome_id, second.epoch(&second_group_id).unwrap()))
            } else { None };
            stop_child(&mut worker.0);
            worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            if prove_pending_cutover {
                assert_eq!(inspect()["lifecycle"]["supersession"], true);
            }
            if inspect()["lifecycle"]["supersession"] == true {
                for _ in original_ordinals.chunks(8) {
                    if inspect()["lifecycle"]["supersession"] == false { break; }
                    query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
                    tick();
                    scheduler_cycles += 1;
                }
                assert_eq!(inspect()["lifecycle"]["supersession"], false, "native removal cutover did not materialize");
            }
            if let Some((welcome_id, reopened_epoch)) = queued_rejoin {
                for _ in 0..8 {
                    if inspect()["epoch"] == reopened_epoch { break; }
                    query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
                    tick();
                    scheduler_cycles += 1;
                }
                assert_eq!(inspect()["epoch"], reopened_epoch);
                assert_eq!(inspect()["lifecycle"]["removed"], false);
                assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[welcome_id]})).is_empty());
                assert_eq!(usage()["bytes"], 0);
                let fresh = second.send_chat("post-retirement-rejoin", &second_group_id, "native chat after terminal cleanup").await.unwrap();
                publish_value(&worker_dir, &relay.url, &scratch.0,
                    &marmot_worker_runtime::Session::transport_json(&fresh).unwrap());
                query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
                tick();
                assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                    "message":{"action":"inspect","transportId":marmot_worker_runtime::Session::message_id_hex(&fresh)}}))["processedTransport"], true);
                println!("phase3_terminal_rejoin_after_cutover {}", json!({"heldDuringCutover":true,"coldRestart":true,
                    "nativePeer":true,"restoredEpoch":reopened_epoch,"schedulerCycles":scheduler_cycles}));
            } else {
                assert_retired_rows();
            }
            let active = orders.send_chat(&group_id, "independent chat after native removal").await.unwrap();
            let received = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"ingest","transport":active}}));
            assert_eq!(received["chats"], json!(["independent chat after native removal"]));
        }
        println!("phase3_active_deferred_quota {}", json!({"signedInputs":rows,"encodedBytes":bytes,"nativeRemoval":removing,
            "rollback":true,"restarted":true,"duplicateExact":true,"retiredBytes":bytes,
            "maximumDeferredMetadataBytesDuringWrite":maximum_deferred_metadata_bytes,
            "restartedWithCutover":prove_pending_cutover,"schedulerCycles":scheduler_cycles,
            "databaseBytes":inspect()["databaseBytes"]}));
        stop_child(&mut worker.0);
        return;
    }
    if scenario == Scenario::FullImages {
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"inspect"}}));
        let progress = std::cell::RefCell::new(Vec::new());
        let cycle = || {
            let log = scratch.0.join("watchdog-wrangler.log");
            let offset = fs::metadata(&log).unwrap().len() as usize;
            due();
            tick();
            let recorded = fs::read_to_string(log).unwrap();
            progress.borrow_mut().extend(recorded[offset..].lines().filter_map(|line| {
                let value: Value = serde_json::from_str(line.get(line.find('{')?..)?).ok()?;
                (value["event"] == "marmot_recovery_cycle" && value["projectId"] == "orders").then_some(value)
            }));
        };
        let image = |action, name, partitioned| json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":action,"image":name,"partitioned":partitioned}});
        let arrival = |id: &str| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_message_arrival","id":id}}))["ordinal"].clone();
        let visible = |name| inspect()["snapshots"].as_array().unwrap().iter().any(|entry| entry == name);
        let ingress = |transport| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"ingest","transport":transport}}));
        cycle();
        let before_rejected = inspect();
        for reserved in ["openmls-retained-anchor-1", "openmls-retained-probe-1", "peel-restore-example"] {
            let (code, reply) = post_status(image("capture_full", reserved, true));
            assert_eq!(code, 400, "{reply}");
            assert!(reply.contains("invalid partitioned image name"), "{reply}");
        }
        assert_eq!(inspect()["revision"], before_rejected["revision"]);
        assert_eq!(inspect()["snapshots"], before_rejected["snapshots"]);
        assert_eq!(post(image("capture_full", "before-extra-history", false))["captured"], true);

        let mut history = Vec::new();
        let mut sealed_large_bytes = 0;
        let append = |index, large| {
            let operation = format!("partitioned-history-{index}");
            let text = if large { format!("{operation} {}", "signed large chat ".repeat(900)) } else { operation.clone() };
            (operation, text)
        };
        for (start, end, name) in [(0, 44, "watchdog-full-large-earlier"), (44, 173, "watchdog-full-large-later")] {
            for index in start..end {
                let (operation, text) = append(index, start == 0);
                let signed = second.send_chat(&operation, &second_group_id, &text).await.unwrap();
                let id = native_output_id(second.storage(), &signed);
                let transport_id = marmot_worker_runtime::Session::message_id_hex(&signed);
                let received = ingress(signed);
                assert_eq!(received["chats"], json!([text]));
                if start == 0 { sealed_large_bytes += received["trace"]["writeBytesByFamily"]["mdk-message"].as_u64().unwrap(); }
                let ordinal = arrival(&id);
                assert!(ordinal.as_u64().unwrap() > history.last().map_or(0, |(_, ordinal): &(String, Value)| ordinal.as_u64().unwrap()));
                history.push((id, ordinal));
                second.note_message_outcome(&operation, "relay_accepted", &transport_id, &relay.url, &operation, "").await.unwrap();
                second.storage().expire_operation_push(&operation, marmot_worker_runtime::clock::unix_ms()).unwrap();
            }
            if start != 0 { profile_phase3_sqlite(&persist, "full-image-before-second-capture", false); }
            assert_eq!(post(image("capture_full", name, true))["capturePending"], true);
            assert!(!visible(name));
            if start == 0 {
                assert_eq!(post(json!({"op":"recover_replay"}))["recovery"]["imageStep"], true);
                assert!(!visible(name));
                stop_child(&mut worker.0);
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
                let active = orders.send_chat(&group_id, "independent traffic during image capture").await.unwrap();
                post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"ingest","transport":active}}));
            }
            for _ in 0..8 {
                cycle();
                if visible(name) { break; }
            }
            assert!(visible(name), "scheduler did not commit the image: {}", inspect());
            assert_eq!(inspect()["lifecycle"]["imageCapture"], false);
        }
        assert!(sealed_large_bytes > 512 * 1024);
        let with_two_images = inspect()["databaseBytes"].clone();
        profile_phase3_sqlite(&persist, "full-image-two-committed", false);
        for (name, expected) in [("watchdog-full-large-earlier", 44), ("watchdog-full-large-later", 173), ("before-extra-history", 0), ("watchdog-full-large-later", 173)] {
            assert_eq!(post(image("restore_full", name, true))["restorePending"], true);
            if expected == 44 {
                let (last, ordinal) = history.last().unwrap();
                assert_eq!(&arrival(last), ordinal);
                assert_eq!(post(json!({"op":"recover_replay"}))["recovery"]["imageStep"], true);
                let before = inspect()["revision"].as_u64().unwrap();
                let (code, reply) = post_status(json!({"op":"recover_replay","fixtureDropImageReply":true}));
                assert_eq!(code, 503, "{reply}");
                assert!(inspect()["revision"].as_u64().unwrap() > before, "preparation should have committed before the lost reply");
                assert_eq!(&arrival(last), ordinal);
                // Reach the exact install boundary without letting the scheduler
                // commit it before the injected rollback.
                for _ in 0..16 {
                    if inspect()["lifecycle"]["imageReady"] == true { break; }
                    assert_eq!(post(json!({"op":"recover_replay"}))["recovery"]["imageStep"], true);
                }
                let ready = inspect();
                profile_phase3_sqlite(&persist, "full-image-restore-prepared", false);
                assert_eq!(ready["lifecycle"]["imageReady"], true);
                let attempt = post(json!({"op":"recover_replay","message":{"qualificationImageFailure":true}}));
                assert_eq!(attempt["recovery"]["state"], "image_commit_rolled_back", "{attempt}");
                let rolled_back = inspect();
                assert_eq!(rolled_back["revision"], ready["revision"]);
                assert_eq!(rolled_back["epoch"], ready["epoch"]);
                assert_eq!(&arrival(last), ordinal);
                stop_child(&mut worker.0);
                worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
            }
            for _ in 0..12 {
                cycle();
                let status = inspect();
                if status["lifecycle"]["imageRestore"] == false && status["lifecycle"]["restoreCleanup"] == false {
                    break;
                }
            }
            let status = inspect();
            assert_eq!(status["lifecycle"]["imageRestore"], false, "{status}");
            assert_eq!(status["lifecycle"]["restoreCleanup"], false, "{status}");
            for (index, (id, ordinal)) in history.iter().enumerate() {
                assert_eq!(arrival(id), if index < expected { ordinal.clone() } else { Value::Null }, "arrival {index} after {name}");
            }
        }
        let after_restore = inspect()["databaseBytes"].clone();
        profile_phase3_sqlite(&persist, "full-image-restored-cleanup-complete", false);
        let event = second.send_chat("image-waits-for-output", &second_group_id,
            "settle the authenticated output before restoring the image").await.unwrap();
        let expected = native_output_id(second.storage(), &event);
        post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"ingest","deferProjection":true,"transport":event}}));
        let output = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"output_page"}}))["events"].clone();
        let pending = output();
        assert_eq!(pending.as_array().unwrap().len(), 1);
        let before_output_fence = inspect();
        for (name, partitioned) in [("before-extra-history", false), ("watchdog-full-large-later", true)] {
            let (code, reply) = post_status(image("restore_full", name, partitioned));
            assert_eq!(code, 400, "{reply}");
            assert!(reply.contains("requires settled group ownership"), "{reply}");
        }
        assert_eq!(output(), pending);
        assert_eq!(inspect()["revision"], before_output_fence["revision"]);
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        assert_eq!(output(), pending);
        due();
        tick();
        assert_eq!(output(), json!([]));
        let scheduler_log = fs::read_to_string(scratch.0.join("watchdog-wrangler.log")).unwrap();
        assert!(scheduler_log.lines().any(|line| line.contains("fixtureOutput") && line.contains(&expected)));
        assert_eq!(post(image("restore_full", "watchdog-full-large-later", true))["restorePending"], true);
        for _ in 0..8 {
            due();
            tick();
            let lifecycle = inspect()["lifecycle"].clone();
            if lifecycle["imageRestore"] == false && lifecycle["restoreCleanup"] == false { break; }
        }
        assert_eq!(inspect()["lifecycle"]["imageRestore"], false);
        assert_eq!(inspect()["lifecycle"]["restoreCleanup"], false);
        assert_eq!(arrival(&expected), Value::Null);
        println!("phase3_full_image_output_fence {}", json!({"inlineFenced":true,"partitionedFenced":true,
            "exactOutputSettledAfterRestart":true,"restoredAfterSettlement":true}));
        assert_eq!(post(image("capture_full", "watchdog-full-source-changed", true))["capturePending"], true);
        assert_eq!(post(json!({"op":"recover_replay"}))["recovery"]["imageStep"], true);
        let fresh = second.send_chat("partitioned-after-restore", &second_group_id, "native after staged restore").await.unwrap();
        assert_eq!(ingress(fresh)["chats"], json!(["native after staged restore"]));
        cycle();
        assert_eq!(inspect()["lifecycle"]["imageCapture"], false);
        assert!(!visible("watchdog-full-source-changed"), "an abandoned source may not publish an image");
        let measured = progress.borrow().clone();
        // The account routes alerts to its configured primary group. Use that
        // group to exercise the exact host publication obligation.
        let primary_image = |action| json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":action,"image":"watchdog-full-publication-fence","partitioned":true}});
        assert_eq!(post(primary_image("capture_full"))["capturePending"], true);
        due();
        tick();
        let operation = "partitioned-image-unsettled-chat";
        let outbound = "publication held before the image switch";
        let prepare = json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "operationId":operation,"text":outbound,"message":{"action":"chat"}});
        let prepared = post(prepare.clone());
        let before_fence = inspect()["revision"].clone();
        let (code, reply) = post_status(primary_image("restore_full"));
        assert_eq!(code, 400, "{reply}");
        assert!(reply.contains("requires settled group ownership"), "{reply}");
        assert_eq!(inspect()["revision"], before_fence);
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        let retry = post(prepare);
        assert_eq!(retry["retry"], true);
        assert_eq!(retry["messageEventId"], prepared["messageEventId"]);
        assert_eq!(retry["message"], prepared["message"]);
        assert_eq!(orders.ingest(serde_json::from_value(retry["message"].clone()).unwrap()).await.unwrap(), [outbound]);
        let receipt = post(json!({"op":"phase2a_receipt","operationId":operation,"message":{
            "role":"message","outcome":"relay_accepted","eventId":retry["messageEventId"],
            "attemptId":operation,"relay":relay.url}}));
        assert_eq!(receipt["phase"], "relay_accepted");
        for field in ["protocolHydrations", "protocolSerializations", "protocolWrites"] {
            assert_eq!(receipt["trace"][field], 0, "{receipt}");
        }
        post(json!({"op":"phase2a_settle_due","message":{"nowMs":marmot_worker_runtime::clock::unix_ms() + 910_000}}));
        assert_eq!(post(primary_image("restore_full"))["restorePending"], true);
        let image_log = scratch.0.join("watchdog-wrangler.log");
        let before_switch = fs::metadata(&image_log).unwrap().len() as usize;
        due();
        tick();
        let image_log = fs::read(image_log).unwrap();
        assert!(String::from_utf8_lossy(&image_log[before_switch..]).contains("fixtureImageAuthoritySwitched"));
        let primary_status = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"inspect"}}));
        let primary = primary_status();
        assert_eq!(primary["lifecycle"]["imageRestore"], false, "{primary}");
        assert_eq!(primary["lifecycle"]["restoreCleanup"], false, "{primary}");

        // A genuine later epoch must not become unreadable by restoring an
        // earlier image. Native consent is the existing floor-change authority.
        let (advance, _) = second.qualification_evolve_membership(cgka_traits::SendIntent::SelfUpdate {
            group_id: second_group_id.clone(),
        }).await.unwrap();
        publish_value(&worker_dir, &relay.url, &scratch.0,
            &marmot_worker_runtime::Session::transport_json(&advance).unwrap());
        let later_epoch = second.epoch(&second_group_id).unwrap();
        // A committed epoch can still have a native convergence follow-up.
        // Let the scheduler settle group ownership before testing the epoch floor.
        let settled_at_later_epoch = |status: &Value| {
            status["epoch"] == later_epoch && status["replay"].is_null()
                && status["lifecycle"]["custody"] == false
        };
        for _ in 0..8 {
            due();
            tick();
            let status = inspect();
            if settled_at_later_epoch(&status) { break; }
            if status["epoch"] == later_epoch && status["replay"]["converge"] == true {
                println!("phase3_full_image_convergence_follow_up {}", json!({
                    "epoch":status["epoch"], "revision":status["revision"], "replay":status["replay"]
                }));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let before_stale = inspect();
        assert!(settled_at_later_epoch(&before_stale), "native recovery did not settle: {before_stale}");
        let (code, reply) = post_status(image("restore_full", "watchdog-full-large-earlier", true));
        assert_eq!(code, 400, "{reply}");
        assert!(reply.contains("predates the committed epoch floor"), "{reply}");
        assert_eq!(inspect()["revision"], before_stale["revision"]);
        assert_eq!(inspect()["epoch"], later_epoch);

        let before_forget = primary_status()["databaseBytes"].as_u64().unwrap();
        let forgotten = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"forget_local"}}));
        assert_eq!(forgotten["forgotten"], true);
        // The latest native epoch can contribute one commit dependency. The
        // retained images and historical application rows stay unopened.
        assert!(forgotten["trace"]["selectedMessageReads"].as_u64().unwrap() <= 1, "{forgotten}");
        assert_eq!(forgotten["trace"]["unrelatedMessageReads"], 0, "{forgotten}");
        assert_eq!(post_status(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"inspect"}})).0, 400);
        let mut after_forget = before_forget;
        for _ in 0..8 {
            due();
            tick();
            let status = primary_status();
            after_forget = status["databaseBytes"].as_u64().unwrap();
            if status["terminalCleanup"] == false && before_forget.saturating_sub(after_forget) > 3 * 1024 * 1024 {
                break;
            }
        }
        assert_eq!(primary_status()["terminalCleanup"], false);
        // The live group and any one committed image occupy less than 3 MiB.
        // Reclaiming over 3 MiB checks both image bodies and the live namespace.
        assert!(before_forget.saturating_sub(after_forget) > 3 * 1024 * 1024);
        profile_phase3_sqlite(&persist, "full-image-separate-group-forgotten", false);
        let sum = |field: &str| measured.iter().filter_map(|row| row[field].as_u64()).sum::<u64>();
        assert!(!measured.is_empty(), "the D1 scheduler must advance staged work");
        println!("phase3_partitioned_images {}", json!({"largeSignedInputs":44,"laterSignedInputs":129,
            "measuredCycles":measured.len(),"schedulerSteps":sum("steps"),"schedulerRecordReads":sum("reads"),
            "schedulerRecordWrites":sum("writes"),"schedulerSealedBytesRead":sum("readBytes"),
            "schedulerSealedBytesWritten":sum("writtenBytes"),"schedulerElapsedMs":sum("elapsedMs"),
            "sealedLargeMessageBytes":sealed_large_bytes,"withTwoImagesSQLiteBytes":with_two_images,
            "afterRestoreSQLiteBytes":after_restore,"arrivalOrdinals":true,"nativeIngress":true,"restarted":true,
            "finalCommitRolledBack":true,"sourceDriftDiscarded":true,"publicationFenceAndExactRetry":true,
            "forgottenGroupOccupiedBytesFreed":before_forget - after_forget}));
        stop_child(&mut worker.0);
        return;
    }
    if scenario == Scenario::Terminal {
        let inspect_request = |group: &str| json!({"op":"phase3_retained_rehearsal",
            "groupIdHex":group,"message":{"action":"inspect"}});
        let forget = || json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"forget_local"}});
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        due();
        tick();
        let rows = std::env::var("MARMOT_INTEROP_TERMINAL_ROWS")
            .map_or(65, |value| value.parse::<usize>().unwrap());
        for index in 0..rows {
            let text = format!("terminal history {index}");
            let operation = format!("terminal-{index}");
            let input = second.send_chat(&operation, &second_group_id, &text).await.unwrap();
            let id = marmot_worker_runtime::Session::message_id_hex(&input);
            let reply = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                "message":{"action":"ingest","transport":input}}));
            assert_eq!(reply["chats"], json!([text]));
            second.note_message_outcome(&operation, "relay_accepted", &id, &relay.url, &operation, "").await.unwrap();
            second.storage().expire_operation_push(&operation, marmot_worker_runtime::clock::unix_ms()).unwrap();
        }
        let deferred = || json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_deferred_usage"}});
        let mut change = json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"fixture_deferred_write","count":3}});
        let seeded = post(change.clone());
        assert_eq!((seeded["rows"].as_u64(), seeded["bytes"].as_u64()), (Some(3), Some(774)));
        let persisted = post(deferred());
        assert_eq!(persisted["bytes"], 774);
        assert!(persisted["trace"]["readsByFamily"]["retained_live_deferred"].is_null(), "{persisted}");
        change["message"]["retire"] = json!(true);
        change["fault"] = json!("before_head");
        assert_eq!(post_status(change.clone()).0, 400);
        assert_eq!(post(deferred())["bytes"], 774);
        change["fault"] = Value::Null;
        let retired = post(change);
        assert_eq!(retired["rows"], 0);
        assert_eq!(retired["bytes"], 0);
        assert_eq!(post(deferred())["rows"], 0);
        let before = post(inspect_request(&second_group));
        let mut interrupted = forget();
        interrupted["fault"] = json!("before_head");
        assert_eq!(post_status(interrupted).0, 400);
        assert_eq!(post(inspect_request(&second_group))["revision"], before["revision"]);
        let late = second.send_chat("forgotten-route-late", &second_group_id, "late input to forgotten copy").await.unwrap();
        publish_value(&worker_dir, &relay.url, &scratch.0,
            &marmot_worker_runtime::Session::transport_json(&late).unwrap());
        let route = second.conversation_route(&second_group_id).unwrap().0;
        worker_json(&format!("{}/control", relay.http), Some(&json!({"holdChatRoute":route})));
        let sync = std::thread::spawn(move || {
            post_raw(port, "orders", br#"{"op":"sync","message":{"relayOnly":true}}"#, true)
        });
        let mut held = false;
        for _ in 0..80 {
            if worker_json(&format!("{}/stats", relay.http), None)["chatPageHeld"] == true {
                held = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(held, "the native relay page was not in flight");
        let forgotten = post(forget());
        worker_json(&format!("{}/control", relay.http), Some(&json!({"releaseChatPage":true})));
        let (status, body) = sync.join().unwrap();
        assert_eq!(status, 200, "{body}");
        let sync: Value = serde_json::from_str(&body).unwrap();
        assert!(sync["pages"].as_array().unwrap().iter().any(|page|
            page["stream"].as_str().is_some_and(|stream| stream.starts_with(&format!("joined:{second_group}:445:")))
                && page["hold"] == "stale_page" && page["ingested"] == 0), "{sync}");
        assert_eq!(forgotten["forgotten"], true);
        assert_eq!(forgotten["trace"]["selectedMessageReads"], 0, "{forgotten}");
        assert_eq!(post_status(inspect_request(&second_group)).0, 400);
        assert_eq!(post(inspect_request(&group))["terminalCleanup"], true);
        let authority = post(inspect_request(&group))["revision"].clone();
        assert_eq!(post_status(json!({"op":"ingest","message":late})).0, 400);
        assert_eq!(post(inspect_request(&group))["revision"], authority);

        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        assert_eq!(post(inspect_request(&group))["terminalCleanup"], true);
        let revision = post(inspect_request(&group))["revision"].as_u64().unwrap();
        stop_child(&mut worker.0);
        let flags = r#"DROP_RECOVERY_RESPONSE = "0"
DROP_TERMINAL_RESPONSE = "1""#;
        fs::write(&config, config_text.replace(r#"DROP_RECOVERY_RESPONSE = "1""#, flags)).unwrap();
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        due();
        tick();
        let interrupted_cleanup = post(inspect_request(&group));
        assert_eq!(interrupted_cleanup["terminalCleanup"], true, "{interrupted_cleanup}");
        assert!(interrupted_cleanup["revision"].as_u64().unwrap() > revision);
        let reinstall = if std::env::var("MARMOT_INTEROP_REJOIN_AFTER_FORGET").as_deref() == Ok("1") {
            use cgka_traits::{MemberId, SendIntent};
            // The Welcome must be newer than the existing forget cutoff.
            tokio::time::sleep(Duration::from_millis(1100)).await;
            second.qualification_evolve_membership(SendIntent::RemoveMembers {
                group_id: second_group_id.clone(),
                members: vec![MemberId::new(hex::decode(account_identity).unwrap())],
            }).await.unwrap();
            let package_event = post(json!({"op":"key_package"}));
            let package = marmot_worker_runtime::Session::key_package_from_relay_event(
                &package_event["event"], account_identity,
            ).unwrap();
            let (_, mut welcomes) = second.qualification_evolve_membership(SendIntent::Invite {
                group_id: second_group_id.clone(), key_packages: vec![package.clone()], initial_admins: Vec::new(),
            }).await.unwrap();
            let welcome = welcomes.pop().unwrap();
            let id = marmot_worker_runtime::Session::message_id_hex(&welcome);
            assert_eq!(post(json!({"op":"ingest","message":welcome}))["custody"], "retained");
            let other_inviter = marmot_worker_runtime::Session::generate().unwrap();
            other_inviter.configure("competing-inbox-peer", account_identity,
                std::slice::from_ref(&relay.url), false).unwrap();
            let (competing_group, mut competing) = other_inviter.create_group(
                "shared-key-package-welcome", "independent invitation using the same KeyPackage",
                vec![package], vec![relay.url.clone()],
            ).await.unwrap();
            let competing = competing.pop().unwrap();
            let competing_id = marmot_worker_runtime::Session::message_id_hex(&competing);
            assert_eq!(post(json!({"op":"ingest","message":competing}))["custody"], "retained");
            assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[id,competing_id]})).is_empty());
            assert_eq!(post(inspect_request(&group))["terminalCleanup"], true);
            assert_eq!(post_status(inspect_request(&second_group)).0, 400);
            assert_eq!(post_status(inspect_request(&hex::encode(competing_group.as_slice()))).0, 400);
            Some((second.epoch(&second_group_id).unwrap(), other_inviter, competing_group, competing))
        } else {
            None
        };
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        let incoming = orders.send_chat(&group_id, "continue while forgetting other conversation").await.unwrap();
        let incoming_id = marmot_worker_runtime::Session::message_id_hex(&incoming);
        publish_value(&worker_dir, &relay.url, &scratch.0,
            &marmot_worker_runtime::Session::transport_json(&incoming).unwrap());
        let started = Instant::now();
        let mut cycles = 0;
        for _ in 0..16 {
            due();
            tick();
            cycles += 1;
            if post(inspect_request(&group))["terminalCleanup"] == false {
                break;
            }
        }
        let mut inspect = inspect_request(&group);
        inspect["message"]["transportId"] = json!(incoming_id);
        let final_state = post(inspect);
        assert_eq!(final_state["terminalCleanup"], false, "{final_state}");
        assert_eq!(final_state["processedTransport"], true, "{final_state}");
        let cleanup_ms = started.elapsed().as_millis();
        let reinstalled = reinstall.is_some();
        if let Some((epoch, other_inviter, competing_id, competing)) = reinstall {
            use cgka_traits::{MemberId, SendIntent};
            let competing_group = hex::encode(competing_id.as_slice());
            let mut installed = None;
            for _ in 0..5 {
                due();
                tick();
                let (status, body) = post_status(inspect_request(&second_group));
                if status == 200 {
                    installed = Some(serde_json::from_str::<Value>(&body).unwrap());
                    break;
                }
            }
            assert_eq!(installed.expect("retained Welcome must install after cleanup")["epoch"], epoch);
            // Pinned MDK's public delivery keeps the matching KeyPackage.
            // Both Welcomes can settle in the original custody order.
            let mut settled_competing = false;
            for _ in 0..5 {
                due();
                tick();
                if post(json!({"op":"ingest","message":competing}))["custody"] == "canonical" {
                    settled_competing = true;
                    break;
                }
            }
            assert!(settled_competing, "shared-KeyPackage Welcome still owns inbox custody");
            assert_eq!(post(inspect_request(&competing_group))["epoch"], other_inviter.epoch(&competing_id).unwrap());
            let log = fs::read_to_string(scratch.0.join("watchdog-wrangler.log")).unwrap();
            let order = |tag: &str| log.lines().position(|line| line.contains("fixtureOutput") && line.contains(tag));
            assert!(order(&second_group).zip(order(&competing_group)).is_some_and(|(first, second)| first < second));
            let competing_chat = other_inviter.send_chat("shared-key-package-ingress", &competing_id,
                "ordinary traffic after the shared-KeyPackage Welcome").await.unwrap();
            let competing_chat_id = marmot_worker_runtime::Session::message_id_hex(&competing_chat);
            publish_value(&worker_dir, &relay.url, &scratch.0,
                &marmot_worker_runtime::Session::transport_json(&competing_chat).unwrap());
            let mut competing_inspection = inspect_request(&competing_group);
            competing_inspection["message"]["transportId"] = json!(competing_chat_id);
            due();
            tick();
            assert_eq!(post(competing_inspection)["processedTransport"], true);
            println!("phase3_shared_key_package_inbox {}", json!({"blockedHeadInstalledFirst":true,
                "secondConversationInstalled":true,"ordinaryPeerIngress":true,"relayCopies":0}));
            let fresh = second.send_chat("after-same-id-reinstall", &second_group_id,
                "same group ID after terminal cleanup").await.unwrap();
            let id = marmot_worker_runtime::Session::message_id_hex(&fresh);
            publish_value(&worker_dir, &relay.url, &scratch.0,
                &marmot_worker_runtime::Session::transport_json(&fresh).unwrap());
            let mut inspect = inspect_request(&second_group);
            inspect["message"]["transportId"] = json!(id);
            for _ in 0..5 {
                due();
                tick();
                if post(inspect.clone())["processedTransport"] == true { break; }
            }
            assert_eq!(post(inspect)["processedTransport"], true);

            // Mint a valid but undelivered invitation after the first cutoff.
            // The second forget must establish its own cutoff and must not
            // consume the KeyPackage while rejecting that older invitation.
            let account_member = MemberId::new(hex::decode(account_identity).unwrap());
            second.qualification_evolve_membership(SendIntent::RemoveMembers {
                group_id: second_group_id.clone(), members: vec![account_member.clone()],
            }).await.unwrap();
            let package_event = post(json!({"op":"key_package"}));
            let package = marmot_worker_runtime::Session::key_package_from_relay_event(
                &package_event["event"], account_identity,
            ).unwrap();
            let (_, mut welcomes) = second.qualification_evolve_membership(SendIntent::Invite {
                group_id: second_group_id.clone(), key_packages: vec![package.clone()], initial_admins: Vec::new(),
            }).await.unwrap();
            let before_second_cutoff = welcomes.pop().unwrap();
            let stale_epoch = second.epoch(&second_group_id).unwrap();
            tokio::time::sleep(Duration::from_millis(1100)).await;
            let mut settled = false;
            for _ in 0..5 {
                let state = post(inspect_request(&second_group));
                let output = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
                    "message":{"action":"output_page"}}));
                if state["lifecycle"]["refusedRepair"].is_null() && state["lifecycle"]["custody"] == false
                    && (state["replay"].is_null() || state["replay"]["parked"] == true)
                    && output["events"] == json!([])
                {
                    settled = true;
                    break;
                }
                due();
                tick();
            }
            assert!(settled, "second forget still has recovery ownership: {}", post(inspect_request(&second_group)));
            assert_eq!(post(forget())["forgotten"], true);
            assert_eq!(post(json!({"op":"ingest","message":before_second_cutoff}))["custody"], "retained");
            for _ in 0..5 {
                due();
                tick();
                assert_eq!(post_status(inspect_request(&second_group)).0, 400,
                    "a Welcome dated before the second forget reinstalled the group");
                if post(inspect_request(&group))["terminalCleanup"] == false { break; }
            }
            assert_eq!(post(inspect_request(&group))["terminalCleanup"], false);

            tokio::time::sleep(Duration::from_millis(1100)).await;
            second.qualification_evolve_membership(SendIntent::RemoveMembers {
                group_id: second_group_id.clone(), members: vec![account_member],
            }).await.unwrap();
            let (_, mut welcomes) = second.qualification_evolve_membership(SendIntent::Invite {
                group_id: second_group_id.clone(), key_packages: vec![package], initial_admins: Vec::new(),
            }).await.unwrap();
            assert_eq!(post(json!({"op":"ingest","message":welcomes.pop().unwrap()}))["custody"], "retained");
            let expected = second.epoch(&second_group_id).unwrap();
            assert!(expected > stale_epoch);
            let mut reopened = None;
            for _ in 0..5 {
                due();
                tick();
                let (status, body) = post_status(inspect_request(&second_group));
                if status == 200 {
                    reopened = Some(serde_json::from_str::<Value>(&body).unwrap());
                    break;
                }
            }
            assert_eq!(reopened.expect("a fresh Welcome must clear the second forget cutoff")["epoch"], expected);
            println!("phase3_terminal_reinstall {}", json!({"epoch":epoch,"retainedDuringCleanup":true,
                "sameGroupId":true,"ordinaryPeerIngress":true,"rejectedBeforeSecondForget":true,
                "freshAfterSecondForgetEpoch":expected}));
        } else {
            assert_eq!(post_status(inspect_request(&second_group)).0, 400);
        }
        println!("phase3_terminal_forget {}", json!({"signedHistoryRows":rows,"cycles":cycles,
            "reinstalled":reinstalled,"cleanupMs":cleanup_ms,
            "transitionTrace":forgotten["trace"],"beforeBytes":before["databaseBytes"],"afterBytes":final_state["databaseBytes"]}));
        stop_child(&mut worker.0);
        return;
    }
    if scenario == Scenario::Selector {
        let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"inspect"}}));
        let update = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "operationId":"selector-checkpoint-update","message":{"action":"self_update"}}));
        let buffered = orders.send_chat(&group_id, "signed input after the selector checkpoint").await.unwrap();
        let buffered_id = native_output_id(orders.storage(), &buffered);
        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"ingest","transport":buffered,"deferProjection":true,"verifyReplayInput":true}}))["retainedRaw"], true);
        let receipt = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "operationId":"selector-checkpoint-update","message":{"action":"ack","eventId":update["messageEventId"],
                "attemptId":"selector-commit","relay":relay.url}}));
        assert_eq!(receipt["phase"], "relay_accepted");
        orders.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
        orders.settle(&group_id).await.unwrap();
        let epoch = inspect()["epoch"].as_u64().unwrap();
        for start in (0..192).step_by(32) {
            post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"fixture_selector_history","start":start,"count":32,"transport":buffered}}));
        }
        let log = scratch.0.join("watchdog-wrangler.log");
        let proofs = || fs::read_to_string(&log).unwrap().lines().filter_map(|line| {
            let item: Value = serde_json::from_str(line.get(line.find(r#"{"fixtureProofThrough":"#)?..)?).ok()?;
            Some((item["fixtureProofThrough"].as_u64()?, item["selectorNodes"].as_u64()?))
        }).collect::<Vec<_>>();
        let due = || query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        stop_child(&mut worker.0);
        let flags = format!(r#"DROP_RECOVERY_RESPONSE = "0"
FIXTURE_SELECTOR_EPOCH = "{epoch}""#);
        fs::write(&config, config_text.replace(r#"DROP_RECOVERY_RESPONSE = "1""#, &flags)).unwrap();
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        due();
        tick();
        let initial_proofs = proofs();
        assert_eq!(initial_proofs.len(), 1, "{initial_proofs:?}");
        let after_lost = inspect();
        assert_eq!(after_lost["replay"]["after"], 0);
        let other_input = second.send_chat("selector-unrelated-commit", &second_group_id,
            "independent activity while holding proof").await.unwrap();
        let handled = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"ingest","transport":other_input}}));
        assert_eq!(handled["chats"], json!(["independent activity while holding proof"]));
        assert!(inspect()["revision"].as_u64().unwrap() > after_lost["revision"].as_u64().unwrap());
        post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"fixture_selector_history","start":192,"count":2,"transport":buffered}}));
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        due();
        tick();
        let resumed = proofs();
        assert_eq!(resumed.len(), 1, "{resumed:?}");
        assert!(resumed[0].0 > initial_proofs[0].0 && resumed[0].1 <= 256, "{initial_proofs:?} {resumed:?}");
        assert_eq!(inspect()["replay"]["after"], 0);
        post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"fixture_selector_history","start":0,"count":1,"retireFirst":true}}));
        stop_child(&mut worker.0);
        worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
        for _ in 0..4 {
            due();
            tick();
            if inspect()["replay"].is_null() { break; }
        }
        let later_proofs = proofs();
        assert!(later_proofs.first().is_some_and(|(through, nodes)| *through < resumed[0].0 && *nodes <= 256),
            "changed prefix did not invalidate its old certificate: {resumed:?} {later_proofs:?}");
        assert_eq!(inspect()["epoch"], epoch);
        assert!(inspect()["replay"].is_null(), "signed buffered replay did not settle");
        let logs = fs::read_to_string(&log).unwrap();
        assert_eq!(logs.lines().filter(|line| line.contains("fixtureOutput") && line.contains(&buffered_id)).count(), 1);
        println!("phase3_durable_selector {}", json!({"first":initial_proofs,"resumed":resumed,
            "afterPrefixChange":later_proofs,"signedOutputs":1}));
        stop_child(&mut worker.0);
        return;
    }
    let second_output = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
        "message":{"action":"output_page"}}));
    let prior_output = second_output();
    let prior_events = prior_output["events"].as_array().unwrap();
    assert_eq!(prior_events.len(), 1);
    assert!(matches!(serde_json::from_value::<cgka_traits::GroupEvent>(prior_events[0].clone()).unwrap(),
        cgka_traits::GroupEvent::GroupJoined {group_id, ..} if group_id == second_group_id));
    let mut canonically_owned = Vec::new();
    if scenario == Scenario::Repeated {
        // The relay can re-serve a full earlier prefix while the cursor is held.
        for index in 0..16 {
            let text = format!("already owned before held window {index}");
            let input = orders.send_chat(&group_id, &text).await.unwrap();
            assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"ingest","transport":input}}))["chats"], json!([text]));
            canonically_owned.push(input);
        }
    }
    let inspect = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"inspect"}}));
    let output = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"output_page"}}));
    let update = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
        "operationId":"scheduler-replay-update","message":{"action":"self_update"}}));
    let rows = std::env::var("MARMOT_INTEROP_REPLAY_ROWS").map_or(65, |value| value.parse::<usize>().unwrap());
    let content_bytes = std::env::var("MARMOT_INTEROP_REPLAY_CONTENT_BYTES").map_or(0, |value| value.parse::<usize>().unwrap());
    let expected = (0..rows).map(|row| format!("scheduled replay {row} {}", "x".repeat(content_bytes))).collect::<Vec<_>>();
    let mut signed_bytes = 0;
    let mut expected_ids = Vec::new();
    for text in &expected {
        let incoming = orders.send_chat(&group_id, text).await.unwrap();
        signed_bytes += incoming.payload.len();
        expected_ids.push(native_output_id(orders.storage(), &incoming));
        let buffered = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"ingest","transport":incoming,"deferProjection":true,"verifyReplayInput":true}}));
        assert_eq!(buffered["retainedRaw"], true);
    }
    let second_update = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
        "operationId":"replay-second-update","message":{"action":"self_update"}}));
    let mut second_signed_bytes = 0;
    let mut second_ids = Vec::new();
    for row in 0..4 {
        let incoming = second.send_chat(&format!("second-replay-input-{row}"), &second_group_id,
            &format!("independent conversation {row}")).await.unwrap();
        second_signed_bytes += incoming.payload.len();
        second_ids.push(native_output_id(second.storage(), &incoming));
        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
            "message":{"action":"ingest","transport":incoming,"deferProjection":true,"verifyReplayInput":true}}))["retainedRaw"], true);
    }
    let old_epoch_input = orders.send_chat(&group_id, "arrived after its source epoch closed").await.unwrap();
    let before = inspect();
    assert_eq!(post_status(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,"operationId":"scheduler-replay-update",
        "message":{"action":"ack","eventId":update["messageEventId"],"attemptId":"replay-confirm","relay":relay.url}})).0, 503);
    assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,"operationId":"replay-second-update",
        "message":{"action":"ack","eventId":second_update["messageEventId"],"attemptId":"replay-second-confirm","relay":relay.url}}))["phase"], "relay_accepted");
    second.ingest(serde_json::from_value(second_update["message"].clone()).unwrap()).await.unwrap();
    let wake = inspect();
    assert_eq!(wake["epoch"].as_u64().unwrap(), before["epoch"].as_u64().unwrap() + 1);
    assert_eq!(wake["replay"]["after"], 0);
    orders.ingest(serde_json::from_value(update["message"].clone()).unwrap()).await.unwrap();
    orders.settle(&group_id).await.unwrap();

    let notify = worker_json(&format!("{endpoint}/v1/diagnostics/test-alert"),
        Some(&json!({"projectId":"nostrmash","transport":"marmot","dispatch":"scheduled"})));
    assert_eq!(notify["queueStatus"], "queued", "{notify}");
    let alert = notify["alertId"].as_str().unwrap();
    let real_cadence = std::env::var("MARMOT_INTEROP_REPLAY_REAL_CADENCE").as_deref() == Ok("1");
    let make_due = || {
        if real_cadence {
            let leases = query("SELECT MAX(lease_until) AS due FROM scheduler_leases WHERE job_name LIKE 'marmot-sync:%'");
            let now = marmot_worker_runtime::clock::unix_ms();
            if let Some(wait) = leases[0]["due"].as_u64().and_then(|due| due.checked_sub(now)) {
                std::thread::sleep(Duration::from_millis(wait + 15));
            }
        } else {
            // Advance only the isolated test clock's claim eligibility. The
            // real D1 lease logic still controls each scheduled invocation.
            query("UPDATE scheduler_leases SET lease_until = 0 WHERE job_name LIKE 'marmot-sync:%'");
        }
    };
    if std::env::var("MARMOT_INTEROP_REPLAY_EXPECT_MANUAL").as_deref() == Ok("1") {
        let baseline = inspect();
        make_due();
        tick();
        let still_waiting = inspect();
        assert_eq!(still_waiting["revision"], baseline["revision"]);
        assert_eq!(still_waiting["replay"], baseline["replay"]);
        assert_eq!(output()["events"], json!([]));
        println!("phase3_scheduled_baseline_replay_unchanged rows={rows}");
        stop_child(&mut worker.0);
        return;
    }
    let started = Instant::now();
    make_due();
    tick();
    let interrupted = inspect();
    assert!(interrupted["replay"]["after"].as_u64().unwrap() > 0, "{interrupted}");
    let page = output();
    let first = page["events"].as_array().unwrap().iter().filter_map(|value| {
        match serde_json::from_value::<cgka_traits::GroupEvent>(value.clone()).unwrap() {
            cgka_traits::GroupEvent::MessageReceived {payload, ..} =>
                Some(cgka_traits::app_event::MarmotAppEvent::decode(&payload).unwrap().content),
            _ => None,
        }
    }).collect::<Vec<_>>();
    assert!(!first.is_empty());
    assert!(expected.starts_with(&first));
    let delivery = query(&format!("SELECT message_state, message_event_id, message_updated_at - created_at AS latency FROM alert_outbox WHERE id = '{alert}'"));
    assert_eq!(delivery[0]["message_state"], "relay_accepted", "{delivery}");
    let first_alert_ms = started.elapsed().as_millis();
    let events = query_relay(&worker_dir, &relay.url, &json!({"kinds":[445],"ids":[delivery[0]["message_event_id"]]}));
    assert_eq!(events.len(), 1);
    assert_eq!(other.ingest(retrieved_transport(events[0].clone())).await.unwrap().len(), 1);
    assert!(other.epoch(&other_group).unwrap() >= 1);

    let stale_ack = |events: Value| post_status(json!({
        "op":"phase3_retained_rehearsal","groupIdHex":group,"message":{"action":"ack_output","events":events}
    }));
    let pending = page["events"].as_array().unwrap();
    if pending.len() > 1 {
        assert_eq!(stale_ack(json!([pending.last().unwrap()])).0, 400);
        assert_eq!(inspect()["revision"], interrupted["revision"]);
    }

    let late = orders.send_chat(&group_id, "arrived on the relay during recovery").await.unwrap();
    let relay_loss = std::env::var("MARMOT_INTEROP_REPLAY_RELAY_LOSS").unwrap_or_default();
    publish_value(&worker_dir, &relay.url, &scratch.0, &marmot_worker_runtime::Session::transport_json(&late).unwrap());
    let cursors_before = inspect()["syncCursors"].clone();
    let transport_id = marmot_worker_runtime::Session::message_id_hex(&late);
    let old_epoch_id = marmot_worker_runtime::Session::message_id_hex(&old_epoch_input);
    for input in canonically_owned {
        publish_value(&worker_dir, &relay.url, &scratch.0, &marmot_worker_runtime::Session::transport_json(&input).unwrap());
    }
    publish_value(&worker_dir, &relay.url, &scratch.0,
        &marmot_worker_runtime::Session::transport_json(&old_epoch_input).unwrap());
    let status_for_late = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
        "message":{"action":"inspect","transportId":transport_id}}));
    let held = post(json!({"op":"sync","message":{"relayOnly":true}}));
    assert!(held["pages"].as_array().unwrap().iter().any(|page| page["stream"] == "group-445"
        && page["hold"] == if relay_loss == "baseline" {"unowned_ingress"} else {"custody_pending"}
        && (relay_loss == "baseline" || page["custodyAccepted"] == 2) && page["ingested"] == 0), "{held}");
    let held_view = status_for_late();
    assert_eq!(held_view["processedTransport"], false);
    let mut additional_custody = Vec::new();
    if relay_loss != "baseline" {
        assert_eq!(post(json!({"op":"ingest","message":late}))["custody"], "retained");
        assert_eq!(status_for_late()["revision"], held_view["revision"]);
        let mut relay_order = [&old_epoch_input, &late].map(|input| {
            let event = marmot_worker_runtime::Session::transport_json(input).unwrap();
            let verified = marmot_worker_runtime::Session::verify_relay_event(
                event, &marmot_worker_runtime::RelayFilter::new(),
            ).unwrap();
            (verified.position, native_output_id(orders.storage(), input))
        });
        relay_order.sort_by(|left, right| left.0.cmp(&right.0));
        expected_ids.extend(relay_order.into_iter().map(|(_, output)| output));
        println!("phase3_exact_ingress_custody {}", held["pages"].as_array().unwrap().iter()
            .find(|page| page["stream"] == "group-445").unwrap());
    }
    if scenario == Scenario::Repeated {
        // The two observed relay inputs already occupy this conversation's
        // queue. Accept a finite continuing workload without evicting either.
        let mut last_revision = held_view["revision"].clone();
        let mut refused_ids = Vec::new();
        for index in 0..20 {
            let suffix = if index == 0 { "x".repeat(55_000) } else { String::new() };
            let input = orders.send_chat(&group_id, &format!("continuing ingress {index} {suffix}")).await.unwrap();
            if index == 0 {
                assert!(input.payload.len() > 64 * 1024);
            }
            let request = json!({"op":"ingest","message":input});
            if index < 14 {
                if index == 0 {
                    let mut interrupted = request.clone();
                    interrupted["fixtureDropCustodyResponse"] = json!(true);
                    assert_eq!(post_status(interrupted).0, 503);
                    let committed_revision = status_for_late()["revision"].clone();
                    assert_ne!(committed_revision, last_revision);
                    assert_eq!(post(request)["custody"], "retained");
                    assert_eq!(status_for_late()["revision"], committed_revision, "lost custody reply admitted a duplicate");
                } else {
                    assert_eq!(post(request)["custody"], "retained");
                }
                additional_custody.push(marmot_worker_runtime::Session::message_id_hex(&input));
                expected_ids.push(native_output_id(orders.storage(), &input));
                last_revision = status_for_late()["revision"].clone();
            } else {
                let (status, response) = post_status(request);
                assert_eq!(status, 400, "{response}");
                assert_eq!(status_for_late()["revision"], last_revision, "refusal changed custody authority");
                refused_ids.push(marmot_worker_runtime::Session::message_id_hex(&input));
            }
        }
        for id in refused_ids {
            assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
                "message":{"action":"inspect","transportId":id}}))["processedTransport"], false);
        }
    }
    let stream_cursor = |value: &Value| value.as_array().unwrap().iter()
        .find(|cursor| cursor["stream"] == "group-445").cloned().unwrap_or(Value::Null);
    assert_eq!(stream_cursor(&held_view["syncCursors"]), stream_cursor(&cursors_before));
    if !relay_loss.is_empty() {
        worker_json(&format!("{}/control", relay.http), Some(&json!({"forgetIds":[transport_id,old_epoch_id]})));
        assert!(query_relay(&worker_dir, &relay.url, &json!({"ids":[transport_id,old_epoch_id]})).is_empty());
    }
    // Reopen both the D1 database and the Durable Object on the committed
    // output from the scheduler request whose response never arrived.
    let first_log = fs::read_to_string(scratch.0.join("watchdog-wrangler.log")).unwrap();
    stop_child(&mut worker.0);
    let repeat_failures = scenario == Scenario::Repeated || std::env::var("MARMOT_INTEROP_REPEATED_OUTPUT_FAILURE").as_deref() == Ok("1");
    let after_restart = if repeat_failures {
        format!("DROP_RECOVERY_RESPONSE = \"0\"\nREFUSE_OUTPUT_GROUP = \"{group}\"")
    } else { "DROP_RECOVERY_RESPONSE = \"2\"".to_owned() };
    fs::write(&config, config_text.replace("DROP_RECOVERY_RESPONSE = \"1\"", &after_restart)).unwrap();
    worker = start_watchdog_workerd(&wrangler, config_path, state, port, &scratch.0);
    assert_eq!(output()["events"], page["events"]);
    let initial_revision = inspect()["revision"].as_u64().unwrap();
    tick();
    assert_eq!(inspect()["revision"], initial_revision, "an overlapping lease performed work");

    let mut cycles = 1;
    make_due();
    tick();
    cycles += 1;
    let lost_settlement = if repeat_failures { 0 } else { pending.len() as u64 };
    if repeat_failures {
        for _ in 0..2 {
            assert_eq!(output()["events"], page["events"], "failed projected output changed committed state");
            make_due();
            tick();
            cycles += 1;
        }
    }
    assert_ne!(output()["events"], page["events"], "committed output survived acknowledgement response loss");
    let stale_revision = inspect()["revision"].clone();
    assert_eq!(stale_ack(page["events"].clone()).0, 400);
    assert_eq!(inspect()["revision"], stale_revision);
    let inspect_second = || post(json!({"op":"phase3_retained_rehearsal","groupIdHex":second_group,
        "message":{"action":"inspect"}}));
    let second_pending = || second_output()["events"] != json!([]);
    while inspect()["replay"].is_object() || output()["events"] != json!([])
        || inspect_second()["replay"].is_object() || second_pending()
        || (relay_loss != "baseline" && status_for_late()["processedTransport"] != true)
        || additional_custody.last().is_some_and(|id| post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"inspect","transportId":id}}))["processedTransport"] != true)
    {
        assert!(cycles < 16, "autonomous replay did not drain");
        make_due();
        tick();
        cycles += 1;
        if cycles == 3 {
            assert!(inspect_second()["replay"].is_null() && !second_pending(), "the second conversation missed its turn");
        }
    }
    assert_eq!(output()["events"], json!([]));
    if relay_loss == "baseline" {
        assert_eq!(status_for_late()["processedTransport"], false);
        println!("phase3_ingress_custody_baseline cursor_held=true relay_available=false exact_input_processed=false");
        stop_child(&mut worker.0);
        return;
    }
    assert_eq!(status_for_late()["processedTransport"], true);
    assert_eq!(post(json!({"op":"ingest","message":late}))["custody"], "canonical");
    for id in additional_custody {
        assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
            "message":{"action":"inspect","transportId":id}}))["processedTransport"], true);
    }
    assert_eq!(post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
        "message":{"action":"inspect","transportId":old_epoch_id}}))["processedTransport"], true);
    let duplicate = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
        "message":{"action":"ingest","transport":late}}));
    assert_eq!(duplicate["chats"], json!([]), "the ordinary relay cursor did not retry the deferred event");
    let continuation = post(json!({"op":"phase3_retained_rehearsal","groupIdHex":group,
        "operationId":"after-autonomous-replay","text":"current conversation after autonomous replay",
        "message":{"action":"chat"}}));
    assert_eq!(orders.ingest(serde_json::from_value(continuation["message"].clone()).unwrap()).await.unwrap(),
        ["current conversation after autonomous replay"]);
    let final_log = fs::read_to_string(scratch.0.join("watchdog-wrangler.log")).unwrap();
    let metrics = first_log.lines().chain(final_log.lines()).filter_map(|line| {
        let start = line.find('{')?;
        let end = line.rfind('}')?;
        let value: Value = serde_json::from_str(line.get(start..=end)?).ok()?;
        (value["event"] == "marmot_recovery_cycle" && value["projectId"] == "orders").then_some(value)
    }).collect::<Vec<_>>();
    let settled: u64 = metrics.iter().filter_map(|row| row["settledOutputs"].as_u64()).sum();
    let chats: u64 = metrics.iter().filter_map(|row| row["settledChats"].as_u64()).sum();
    let exact_output_ids = |tag: &str| first_log.lines().chain(final_log.lines()).filter_map(|line| {
        let (_, json) = line.split_once("{\"fixtureOutput\":")?;
        let row: Value = serde_json::from_str(json.strip_suffix('}')?).ok()?;
        (row["group"] == tag).then(|| row["ids"].as_array().unwrap().clone())
    }).flatten().collect::<Vec<_>>();
    assert_eq!(exact_output_ids(&group), json!(expected_ids).as_array().unwrap().clone());
    assert_eq!(exact_output_ids(&second_group), json!(second_ids).as_array().unwrap().clone());
    let lost_chats = if repeat_failures { 0 } else { first.len() as u64 };
    let application_outputs = (expected_ids.len() + second_ids.len()) as u64;
    assert_eq!(chats + lost_chats, application_outputs, "{metrics:?}");
    assert_eq!(settled + lost_settlement, application_outputs + prior_events.len() as u64, "{metrics:?}");
    if repeat_failures {
        assert_eq!(metrics.iter().filter(|row| row["blockedGroups"] == 1).count(), 2, "{metrics:?}");
        assert_eq!(metrics[1]["settledChats"], 4, "independent output did not settle during failure");
    }
    println!("phase3_scheduled_recovery {}", json!({
        "rows":rows,"signedBytes":signed_bytes,"cycles":cycles,"elapsedMs":started.elapsed().as_millis(),
        "realCadence":real_cadence,
        "exactOutputSequence":true,
        "freshAlertObservedMs":first_alert_ms,"freshAlertRelayLatencyMs":delivery[0]["latency"],
        "settledOutputs":settled+lost_settlement,"lostSettlementOutputs":lost_settlement,
        "settledChats":chats+lost_chats,"repeatedOutputFailures":repeat_failures,
        "secondGroupRows":4,"secondGroupSignedBytes":second_signed_bytes,"cycleMetrics":metrics,
        "databaseBytes":inspect()["databaseBytes"]
    }));
    stop_child(&mut worker.0);
}
