#[tokio::test]
#[ignore = "requires the isolated buffered provider WASM build"]
async fn canonical_mdk_buffered_replay_restarts_through_authenticated_pages() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_workerd(&worker_dir, &persist.0);
    let mut guard = KillProcess(server.id());
    let call = |op| {
        let result = post(json!({"op":op}));
        assert_ne!(result["ok"], false, "{op}: {result}");
        result
    };
    let native = OfficialRecipient::generate().unwrap();
    let mut package = native.fresh_key_package().await.unwrap();
    package.source = Some(cgka_traits::KeyPackageSource {
        event_id: MessageId::new([14; 32]),
    });
    let seed = post(json!({
        "op":"probe_seed_ledger",
        "text":serde_json::to_string(&(native.public_key_hex(), package)).unwrap()
    }));
    assert_eq!(seed["revision"], 1, "{seed}");
    let group = native
        .join_welcome(serde_json::from_value(seed["welcome"].clone()).unwrap())
        .await
        .unwrap();
    call("probe_update_stage");
    let mut relay_event = None;
    let mut ordinals = Vec::new();
    let mut wrapper_ids = Vec::new();
    for index in 0..7 {
        let message = if index == 5 {
            native.send_app(&group, 7, "+").await.unwrap()
        } else {
            native
                .send_chat(&group, &format!("actual buffered {index}"))
                .await
                .unwrap()
        };
        wrapper_ids.push(hex::encode(message.id.as_slice()));
        if index == 5 {
            relay_event = Some(serde_json::from_slice::<Value>(&message.payload).unwrap());
        }
        let buffer = post(
            json!({"op":"probe_dynamic_ingest","text":serde_json::to_string(&message).unwrap()}),
        );
        let ordinal = buffer["ordinal"]
            .as_u64()
            .unwrap_or_else(|| panic!("{buffer}"));
        assert!(ordinals.last().is_none_or(|last| *last < ordinal));
        assert!(buffer["trace"].get("protocol-messages").is_none());
        ordinals.push(ordinal);
    }
    let existent = post(json!({"op":"probe_dynamic_point","text":wrapper_ids[1]}));
    assert_eq!(existent["present"], true, "{existent}");
    assert!(existent["trace"].get("protocol-messages").is_none());
    let absent = post(json!({"op":"probe_dynamic_point","text":"ab".repeat(32)}));
    assert_eq!(absent["present"], false, "{absent}");
    let missing_index =
        post(json!({"op":"probe_dynamic_missing_identity_proof","text":wrapper_ids[1]}));
    assert_eq!(missing_index["refused"], true, "{missing_index}");
    let nested = post(json!({"op":"probe_dynamic_overlay_checks","text":wrapper_ids[1]}));
    assert_eq!(nested["sticky"], true, "{nested}");
    assert_eq!(nested["rolledBack"], true, "{nested}");
    let refused = post(json!({"op":"probe_dynamic_fixture_refuse","text":ordinals[0].to_string()}));
    assert_eq!(refused["state"], "Failed", "{refused}");
    let refused_suffix =
        post(json!({"op":"probe_dynamic_fixture_refuse","text":ordinals[5].to_string()}));
    assert_eq!(refused_suffix["state"], "Failed", "{refused_suffix}");
    let idle_input =
        post(json!({"op":"probe_dynamic_fixture_refuse","text":ordinals[6].to_string()}));
    assert_eq!(idle_input["state"], "Failed", "{idle_input}");

    let aborted = call("probe_dynamic_confirm_abort");
    assert_eq!(aborted["rolledBack"], true);
    assert_eq!(call("probe_update_receipt")["receipt"]["accepted"], false);
    assert_eq!(call("probe_dynamic_step")["complete"], true);
    let confirmed = call("probe_dynamic_confirm");
    assert_eq!(confirmed["epochAfter"], 2);
    assert_eq!(call("probe_update_receipt")["receipt"]["accepted"], true);
    let corrupt = call("probe_dynamic_faults");
    assert_eq!(corrupt["revision"], confirmed["revision"]);
    assert_eq!(
        corrupt["refused"],
        json!(["omitted-matching-record", "substituted-matching-record"])
    );

    let omitted = post(json!({"op":"probe_dynamic_omit"}));
    assert_eq!(omitted["ok"], false, "{omitted}");
    let aborted_page = call("probe_dynamic_abort");
    assert_eq!(aborted_page["rolledBack"], true);
    assert_eq!(aborted_page["revision"], confirmed["revision"]);
    let first = call("probe_dynamic_step");
    assert_eq!(
        first["output"]["chats"],
        json!(["actual buffered 1", "actual buffered 2"])
    );
    assert!(first["trace"].get("protocol-messages").is_none(), "{first}");
    assert!(first["messageMutations"].as_u64().unwrap() > 2, "{first}");
    assert_eq!(first["calls"]["buffered_replay_page"], 1);
    let group_sizes = call("probe_dynamic_group_payload_sizes");
    assert_eq!(
        group_sizes["plainBytes"],
        first["trace"]["protocol-group"]["plainBytesWritten"]
    );

    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let recovered = call("probe_dynamic_step");
    assert_eq!(recovered["revision"], first["revision"]);
    assert_eq!(recovered["output"], first["output"]);
    assert!(recovered["trace"].get("protocol-group").is_none());
    let acknowledge = |result: &Value| {
        let token = result["output"]["revision"].as_i64().unwrap().to_string();
        let ack = post(json!({"op":"probe_dynamic_ack","text":token}));
        assert_ne!(ack["ok"], false, "{ack}");
    };
    acknowledge(&first);
    let reopened_older =
        post(json!({"op":"probe_dynamic_fixture_reopen","text":ordinals[0].to_string()}));
    assert_eq!(reopened_older["state"], "Retryable", "{reopened_older}");
    assert_eq!(reopened_older["calls"]["refused_raw_repair_page"], 1);
    let release =
        post(json!({"op":"probe_dynamic_fixture_release","text":ordinals[5].to_string()}));
    assert_eq!(release["releasePending"], true, "{release}");
    let absent_after_release = post(json!({"op":"probe_dynamic_point","text":wrapper_ids[5]}));
    assert_eq!(
        absent_after_release["present"], false,
        "{absent_after_release}"
    );

    let second = call("probe_dynamic_step");
    assert_eq!(
        second["output"]["chats"],
        json!(["actual buffered 3", "actual buffered 4"])
    );
    acknowledge(&second);
    let third = call("probe_dynamic_step");
    assert_eq!(third["output"]["chats"], json!(["actual buffered 0"]));
    acknowledge(&third);
    let complete = call("probe_dynamic_step");
    assert_eq!(complete["complete"], true, "{complete}");
    assert!(complete["trace"].get("protocol-group").is_none());
    let restored_while_idle =
        post(json!({"op":"probe_dynamic_fixture_reopen","text":ordinals[6].to_string()}));
    assert_eq!(
        restored_while_idle["state"], "Retryable",
        "{restored_while_idle}"
    );
    let from_idle = call("probe_dynamic_step");
    assert_eq!(from_idle["output"]["chats"], json!(["actual buffered 6"]));
    acknowledge(&from_idle);
    let complete = call("probe_dynamic_step");
    assert_eq!(complete["complete"], true, "{complete}");

    // Lose the process after the upstream release commits. The authenticated
    // release obligation survives and no ordinary cursor rewind is needed.
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let mut relay = start_relay(&worker_dir);
    let relay_guard = KillProcess(relay.child.id());
    let missing = post(json!({"op":"probe_dynamic_rediscover","text":relay.url}));
    assert_eq!(missing["releasePending"], true, "{missing}");
    assert_eq!(missing["revision"], complete["revision"]);
    publish_value(&worker_dir, &relay.url, &persist.0, &relay_event.unwrap());
    let found = post(json!({"op":"probe_dynamic_rediscover","text":relay.url}));
    assert_eq!(found["behindCursor"], true, "{found}");
    assert_eq!(found["disposition"], "Processed", "{found}");
    assert_eq!(found["output"], Value::Null, "{found}");
    assert_eq!(found["releasePending"], false, "{found}");
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let terminal = post(json!({"op":"probe_dynamic_point", "text":wrapper_ids[5]}));
    assert_eq!(terminal["processedTransport"], true, "{terminal}");

    assert_eq!(
        post(json!({"op":"probe_dynamic_rediscover","text":relay.url}))["complete"],
        true
    );
    drop(relay_guard);
    let _ = relay.child.wait();

    let fence = post(json!({"op":"probe_dynamic_scope_fence","text":wrapper_ids[1]}));
    assert_eq!(fence["nestedRefused"], true, "{fence}");
    assert_eq!(fence["staleRefused"], true, "{fence}");
    assert_eq!(fence["separateScope"], true, "{fence}");
    let cold_before = post(json!({"op":"probe_dynamic_cold_send","text":"alert"}));
    assert_ne!(cold_before["ok"], false, "{cold_before}");
    let terminal_rows = std::env::var("WATCHDOG_PHASE3_HISTORY_ROWS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|rows| (96..=16_384).contains(rows))
        .unwrap_or(96);
    for offset in (0..terminal_rows).step_by(64) {
        let amount = (terminal_rows - offset).min(64);
        let seed = post(json!({"op":"probe_dynamic_history","text":amount.to_string()}));
        assert_eq!(seed["seeded"], amount, "{seed}");
    }
    let cold_after = post(json!({"op":"probe_dynamic_cold_send","text":"alert-scale"}));
    assert_ne!(cold_after["ok"], false, "{cold_after}");
    for cold in [&cold_before, &cold_after] {
        assert!(cold["trace"].get("protocol-messages").is_none(), "{cold}");
        assert!(
            cold["maxSelectorNodeJsonBytes"].as_u64().unwrap() <= 16 * 1024,
            "{cold}"
        );
        assert!(
            cold["trace"]["mdk-message"]["rowsRead"]
                .as_u64()
                .unwrap_or(0)
                < 16,
            "{cold}"
        );
    }
    println!(
        "phase3_mdk_buffered_replay {}",
        json!({
            "pages":[first,second,third],"reopened":recovered,"abortedPage":aborted_page,"complete":complete,"olderBecameEligible":true,"idleWake":from_idle,"rediscovery":found,"missingBeforePublication":missing,"terminalHistoryRows":terminal_rows,"coldBefore":cold_before,"coldAfter":cold_after,"scopeFence":fence,"compatibilityGroup":group_sizes
        })
    );
    drop(guard);
    let _ = server.wait();
}

#[tokio::test]
#[ignore = "requires the isolated typed protocol WASM build"]
async fn typed_protocol_image_import_reopens_with_legacy_keys_and_native_peer() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_workerd(&worker_dir, &persist.0);
    let mut guard = KillProcess(server.id());
    let native = OfficialRecipient::generate().unwrap();
    let mut package = native.fresh_key_package().await.unwrap();
    package.source = Some(cgka_traits::KeyPackageSource {
        event_id: MessageId::new([12; 32]),
    });
    let seed = post(json!({
        "op":"probe_seed","text":serde_json::to_string(&(native.public_key_hex(), package)).unwrap()
    }));
    assert_eq!(seed["revision"], 1, "{seed}");
    let group = native
        .join_welcome(serde_json::from_value(seed["welcome"].clone()).unwrap())
        .await
        .unwrap();
    let import = post(json!({"op":"probe_typed_import"}));
    assert_eq!(import["revision"], 2, "{import}");
    assert!(import["source"]["sealedBytes"].as_u64().unwrap() > 0);
    assert_eq!(import["trace"]["mls-item"]["rowsWritten"], 3);
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let restore = post(json!({"op":"probe_typed_restore"}));
    assert_eq!(restore["revision"], 3, "{restore}");
    assert_eq!(restore["epoch"], import["epoch"]);
    assert_eq!(restore["trace"]["mls-item"]["rowsDeleted"], 2);
    let send = post(json!({"op":"probe_send"}));
    assert_eq!(send["revision"], 4, "{send}");
    let msg = post(json!({"op":"probe_peer_message"}));
    let found = native
        .ingest(serde_json::from_value(msg["message"].clone()).unwrap())
        .await
        .unwrap();
    assert_eq!(found, ["synthetic notification"]);
    assert!(native.project_chat(&group).is_ok());
    println!(
        "phase3_typed_protocol_images {}",
        json!({"import":import,"restore":restore,"peerDecrypted":true})
    );
    drop(guard);
    let _ = server.wait();
}

#[tokio::test]
#[ignore = "requires isolated replacement-Welcome qualification"]
async fn replacement_welcome_commits_a_bounded_refused_repair_wake() {
    phase3_replacement_fixture(false, None).await;
}

#[tokio::test]
#[ignore = "requires isolated replacement-Welcome qualification"]
async fn authoritative_prior_repair_progresses_after_a_second_real_removal() {
    phase3_replacement_fixture(true, None).await;
}

#[tokio::test]
#[ignore = "requires isolated replacement-Welcome qualification"]
async fn sparse_supersession_exact_epoch_completes_without_matching_rows() {
    phase3_replacement_fixture(false, Some(SparseFixture::Mixed)).await;
}

#[tokio::test]
#[ignore = "requires isolated replacement-Welcome qualification"]
async fn sparse_single_state_hole_completes_exact_epoch_proof() {
    phase3_replacement_fixture(false, Some(SparseFixture::SameState)).await;
}

#[tokio::test]
#[ignore = "requires isolated replacement-Welcome qualification"]
async fn sparse_residue_collision_resumes_after_restart_and_rejects_source_changes() {
    phase3_replacement_fixture(false, Some(SparseFixture::Collision)).await;
}

#[derive(Clone, Copy, PartialEq)]
enum SparseFixture {
    Mixed,
    SameState,
    Collision,
}

async fn phase3_replacement_fixture(repeat_replacement: bool, sparse_selection: Option<SparseFixture>) {
    use cgka_traits::message::MessageState;
    use cgka_traits::storage::{GroupStorage, MessageStorage};
    use cgka_traits::{EpochId, MemberId, SendIntent};
    use marmot_worker_runtime::{message_content, MessageContent, Session};

    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let freeze_key: [u8; 32] = hex::decode(
        std::fs::read_to_string(worker_dir.join(".dev.vars"))
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("MARMOT_STORAGE_KEY="))
            .unwrap(),
    )
    .unwrap()
    .try_into()
    .unwrap();
    let persist = TestDirectory::new();
    let mut server = start_workerd(&worker_dir, &persist.0);
    let mut guard = KillProcess(server.id());
    let owner = Session::generate().unwrap();
    let member = Session::generate().unwrap();
    let relays = vec!["wss://relay.example".to_owned()];
    owner
        .configure(SENDER, &member.public_key_hex(), &relays, false)
        .unwrap();
    member
        .configure(SENDER, &owner.public_key_hex(), &relays, false)
        .unwrap();
    let mut package = member.fresh_key_package().await.unwrap();
    package.source = Some(cgka_traits::KeyPackageSource {
        event_id: MessageId::new([32; 32]),
    });
    let (group, mut welcomes) = owner
        .create_group("welcome", "replacement fixture", vec![package], relays)
        .await
        .unwrap();
    member.join_welcome(welcomes.pop().unwrap()).await.unwrap();
    let historical = owner
        .send_chat("historical", &group, "retained historical application")
        .await
        .unwrap();
    assert_eq!(
        member.ingest(historical.clone()).await.unwrap(),
        ["retained historical application"]
    );

    let identity = MemberId::new(hex::decode(member.public_key_hex()).unwrap());
    let (removal, _) = owner
        .probe_evolve_membership(SendIntent::RemoveMembers {
            group_id: group.clone(),
            members: vec![identity],
        })
        .await
        .unwrap();
    member.probe_realize_removal(&group, removal).await.unwrap();
    let removed = member.storage().get_group(&group).unwrap();
    assert!(
        removed.removed,
        "canonical removal has to precede the replacement"
    );

    let retained = member.storage().list_messages(&group, EpochId(0)).unwrap();
    let obsolete = retained
        .iter()
        .find(|row| message_content(row).0 == MessageContent::Commit)
        .unwrap();
    let historical_application = retained
        .iter()
        .find(|row| {
            message_content(row).0 == MessageContent::Application
                && row.state == MessageState::Processed
        })
        .unwrap();
    // Model an unresolved legacy disposition on authentic prior-epoch commit
    // content. The replacement alone is responsible for making it terminal.
    member
        .storage()
        .update_message_state(&obsolete.id, MessageState::Sent)
        .unwrap();
    let mut synthetic_ids = Vec::new();
    // These are synthetic legacy ledger identities with authentic prior-epoch
    // MLS commit bytes. They drive selector pressure beyond the old cap.
    let scale = std::env::var("WATCHDOG_PHASE3_SUPERSESSION_SCALE_ROWS")
        .ok()
        .and_then(|text| text.parse::<u32>().ok())
        .filter(|rows| (65..=3_970).contains(rows))
        .unwrap_or(65);
    let dense = if sparse_selection.is_some() { 3970 } else { scale };
    for number in 0..65u32 {
        let mut row = obsolete.clone();
        row.state = if number % 2 == 0 {
            MessageState::Created
        } else {
            MessageState::Retryable
        };
        let mut synthetic = [100u8; 32];
        synthetic[..4].copy_from_slice(&number.to_be_bytes());
        row.id = MessageId::new(synthetic);
        row.epoch = EpochId(50 + u64::from(number));
        synthetic_ids.push(hex::encode(row.id.as_slice()));
        member.storage().put_message(&row).unwrap();
    }
    let obsolete = hex::encode(obsolete.id.as_slice());
    let preserved = hex::encode(historical_application.id.as_slice());

    let mut recovery = member.fresh_key_package().await.unwrap();
    recovery.source = Some(cgka_traits::KeyPackageSource {
        event_id: MessageId::new([17; 32]),
    });
    let (_, mut welcome) = owner
        .probe_evolve_membership(SendIntent::Invite {
            group_id: group.clone(),
            key_packages: vec![recovery],
            initial_admins: Vec::new(),
        })
        .await
        .unwrap();
    let payload = serde_json::to_string(&welcome.pop().unwrap()).unwrap();
    let mut release_events = Vec::new();
    let mut received = Vec::new();
    for number in 0..66 {
        let chat = owner
            .send_chat(
                &format!("during-removal-{number}"),
                &group,
                &format!("removed interval {number}"),
            )
            .await
            .unwrap();
        let event: Value = serde_json::from_slice(&chat.payload).unwrap();
        let event_id = hex::encode(chat.id.as_slice());
        received.push((event["created_at"].as_u64().unwrap(), event_id));
        if number < 2 {
            release_events.push(event);
        }
        assert!(member.ingest(chat.clone()).await.unwrap().is_empty());
        // Emulate the old local disposition on real raw bytes. Current native
        // MDK writes Retryable for this path, so a modern source has no Failed
        // legacy backlog for the replacement-repair selector to exercise.
        let row = member.storage().get_message(&chat.id).unwrap();
        assert_eq!(row.state, MessageState::Retryable);
        member
            .storage()
            .update_message_state(&chat.id, MessageState::Failed)
            .unwrap();
    }
    let after_source = if repeat_replacement {
        let event = owner
            .send_chat("late-refusal", &group, "outside the original repair source")
            .await
            .unwrap();
        member.ingest(event.clone()).await.unwrap();
        let row = member.storage().get_message(&event.id).unwrap();
        assert_eq!(row.state, MessageState::Retryable);
        Some(hex::encode(event.id.as_slice()))
    } else {
        None
    };
    let cursor = received.iter().map(|(stamp, _)| *stamp).max().unwrap() + 1;
    member
        .note_sync_page("group-445", &[(cursor, "ab".repeat(32))], 20, true)
        .unwrap();
    let source = member.seal_protocol_state(&freeze_key, SENDER).unwrap();
    assert!(
        source.len() * 2 + 1024 < 256 * 1024,
        "source sealed bytes: {}",
        source.len()
    );
    let initial = post(json!({
        "op":"probe_seed_removed",
        "text":json!({"sealed_hex":hex::encode(&source),"account":member.public_key_hex(),"group":group}).to_string()
    }));
    assert_eq!(initial["revision"], 1, "{initial}");
    assert_eq!(initial["removed"], true);
    let mut revision = 1;
    if dense > 65 {
        for start in (65..dense).step_by(64) {
            let count = (dense - start).min(64);
            let op = match sparse_selection {
                Some(SparseFixture::SameState) => "probe_dynamic_supersession_single_state_seed",
                Some(SparseFixture::Mixed) => "probe_dynamic_supersession_sparse_seed",
                Some(SparseFixture::Collision) => "probe_dynamic_supersession_collision_seed",
                None => "probe_dynamic_supersession_scale_seed",
            };
            let seeded = post(json!({"op":op,"text":json!([start,count]).to_string()}));
            assert_eq!(seeded["seeded"], count, "{seeded}");
            revision += 1;
        }
        for (_, id) in &received[64..=65] {
            let moved = post(json!({"op":"probe_dynamic_supersession_scale_move_raw","text":id}));
            revision += 1;
            assert_eq!(moved["revision"], revision, "{moved}");
        }
    }
    let interrupted = post(json!({"op":"probe_dynamic_replace_abort","text":payload}));
    assert_eq!(interrupted["rolledBack"], true, "{interrupted}");
    assert_eq!(interrupted["revision"], revision);
    let point = |id: &str| post(json!({"op":"probe_dynamic_point", "text":id}));
    assert_eq!(point(&obsolete)["state"], "Sent");
    let installed = post(json!({"op":"probe_dynamic_replace","text":payload}));
    assert_eq!(installed["repairPending"], true, "{installed}");
    assert_eq!(installed["revision"], revision + 1);
    assert!(installed["epoch"].as_u64().unwrap() > removed.epoch.0);
    assert_eq!(installed["floor"], removed.epoch.0);
    assert_eq!(point(&obsolete)["state"], "EpochInvalidated");
    assert_eq!(point(&preserved)["state"], "Processed");
    assert_eq!(
        post(json!({"op":"probe_dynamic_step"}))["repairPending"],
        true
    );
    let aborted = post(json!({"op":"probe_dynamic_repair_abort"}));
    assert_eq!(aborted["rolledBack"], true, "{aborted}");
    assert_eq!(aborted["revision"], revision + 1);
    assert_eq!(installed["supersessionPending"], true);
    if sparse_selection == Some(SparseFixture::Collision) {
        let mut middle = [100u8; 32];
        middle[..4].copy_from_slice(&1998u32.to_be_bytes());
        let middle = hex::encode(middle);
        let selector = |token: Option<&Value>| json!({
            "op":"probe_dynamic_supersession_selector_retry", "text":json!([49,token]).to_string()
        });
        let (status, error) = post_raw(standalone_port(), SENDER, &serde_json::to_vec(&json!({
            "op":"probe_dynamic_supersession_witness","text":"49"
        })).unwrap(), true);
        assert_eq!(status, 200);
        assert!(error.contains("message query exceeded its authenticated route envelope"), "{error}");
        for include_matches in [false, true] {
            let mut before = post(json!({"op":"probe_dynamic_supersession_status"}));
            let first = post(selector(None));
            assert_eq!(first["selectorPending"], true, "{first}");
            let mut last = first["examinedThrough"].as_u64().unwrap();
            assert!(last > 0);
            let mut token = first["selectorContinuation"].clone();
            let mut appended = None;
            stop_child(&mut server);
            server = start_workerd(&worker_dir, &persist.0);
            guard.0 = server.id();
            let mut finished = false;
            for step in 0..8 {
                let result = post(selector(Some(&token)));
                println!("phase3_collision_page matches={include_matches} step={step} {}", json!({
                    "examinedThrough":result["examinedThrough"], "selectorNodes":result["selectorNodes"], "trace":result["trace"]
                }));
                if result["selectorPending"] == false {
                    let expected = if let Some(appended) = appended {json!([synthetic_ids[0], middle, appended])} else {json!([])};
                    assert_eq!(result["range"], expected, "{result}");
                    finished = true;
                    break;
                }
                assert!(result["range"].is_null(), "{result}");
                assert!(result["selectorNodes"].as_u64().unwrap() <= 256, "{result}");
                let next = result["examinedThrough"].as_u64().unwrap();
                assert!(next > last, "{result}");
                last = next;
                token = result["selectorContinuation"].clone();
                if include_matches && result["proofComplete"] == true && appended.is_none() {
                    let reply = post(json!({"op":"probe_dynamic_supersession_collision_append","text":synthetic_ids[0]}));
                    assert_eq!(reply["ordinal"], 4096);
                    before = post(json!({"op":"probe_dynamic_supersession_status"}));
                    appended = Some(reply["id"].clone());
                }
            }
            assert!(finished);
            assert_eq!(post(json!({"op":"probe_dynamic_supersession_status"})), before);
            if !include_matches {
                let changed = post(json!({"op":"probe_dynamic_supersession_collision_matches",
                    "text":json!([synthetic_ids[0], middle]).to_string()}));
                assert!(changed["revision"].as_u64().unwrap() > before["revision"].as_u64().unwrap());
                let (_, stale) = post_raw(standalone_port(), SENDER, &serde_json::to_vec(&selector(Some(&token))).unwrap(), true);
                assert!(stale.contains("selector source changed"), "{stale}");
            }
        }
        drop(guard);
        let _ = server.wait();
        return;
    }
    if let Some(shape) = sparse_selection {
        let single_state = shape == SparseFixture::SameState;
        let before = post(json!({"op":"probe_dynamic_supersession_status"}));
        let query = json!({"op":"probe_dynamic_supersession_witness","text":"49"});
        let result = post(query);
        assert_eq!(result["witness"], true, "{result}");
        assert_eq!(result["range"], json!([]), "{result}");
        assert!(result["trace"]["mdk-selector"]["rowsRead"].as_u64().unwrap() <= 32, "{result}");
        let suffix = post(json!({"op":"probe_dynamic_supersession_witness","text":"113"}));
        assert_eq!(suffix["range"], json!([synthetic_ids[63]]), "{suffix}");
        println!("phase3_sparse_supersession {}", json!({"singleState":single_state,"trace":result["trace"]}));
        assert_eq!(post(json!({"op":"probe_dynamic_supersession_status"})), before);
        drop(guard);
        let _ = server.wait();
        return;
    }
    let witness = post(json!({"op":"probe_dynamic_supersession_witness","text":"50"}));
    assert_eq!(witness["witness"], true, "{witness}");
    assert_eq!(witness["range"], json!([synthetic_ids[0]]));
    let interrupted_sweep = post(json!({"op":"probe_dynamic_supersession_abort"}));
    assert_eq!(interrupted_sweep["rolledBack"], true, "{interrupted_sweep}");
    assert_eq!(interrupted_sweep["revision"], revision + 1);
    assert!(post(json!({"op":"probe_dynamic_supersession_status"}))["audit"].is_null());
    let upsert = post(json!({"op":"probe_dynamic_supersession_upsert","text":synthetic_ids[0]}));
    assert_eq!(upsert["revision"], revision + 2, "{upsert}");
    let reinsert =
        post(json!({"op":"probe_dynamic_supersession_reinsert","text":synthetic_ids[1]}));
    assert_eq!(reinsert["revision"], revision + 3, "{reinsert}");
    assert!(reinsert["ordinal"].as_u64().unwrap() > upsert["ordinal"].as_u64().unwrap());
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    assert_eq!(point(&synthetic_ids[0])["state"], "Sent");
    assert_eq!(point(&synthetic_ids[1])["state"], "Sent");
    assert_eq!(point(&synthetic_ids[2])["state"], "EpochInvalidated");
    let witness = post(json!({"op":"probe_dynamic_supersession_witness","text":"50"}));
    assert!(witness["range"].as_array().unwrap().is_empty(), "{witness}");
    let first = post(json!({"op":"probe_dynamic_repair"}));
    assert_eq!(first["remaining"], 62, "{first}");
    assert_eq!(first["reopened"], 2);
    if repeat_replacement {
        let identity = MemberId::new(hex::decode(member.public_key_hex()).unwrap());
        let (removal, _) = owner
            .probe_evolve_membership(SendIntent::RemoveMembers {
                group_id: group.clone(),
                members: vec![identity],
            })
            .await
            .unwrap();
        let removed = post(
            json!({"op":"probe_dynamic_repair_fixture_remove","text":serde_json::to_string(&removal).unwrap()}),
        );
        assert_eq!(removed["removed"], true, "{removed}");
        assert_eq!(removed["oldRepairPending"], true);
        let late_id = after_source.as_ref().unwrap();
        let late = post(json!({"op":"probe_dynamic_repair_fixture_late_refuse","text":late_id}));
        assert_ne!(late["ok"], false, "{late}");
        assert_eq!(point(late_id)["state"], "Failed");
        let prepared = post(json!({"op":"probe_dynamic_repair_fixture_key_package"}));
        let mut package: cgka_traits::KeyPackage =
            serde_json::from_value(prepared["keyPackage"].clone()).unwrap();
        package.source = Some(KeyPackageSource {
            event_id: MessageId::new([93; 32]),
        });
        let (_, mut welcomes) = owner
            .probe_evolve_membership(SendIntent::Invite {
                group_id: group.clone(),
                key_packages: vec![package],
                initial_admins: Vec::new(),
            })
            .await
            .unwrap();
        let second = serde_json::to_string(&welcomes.pop().unwrap()).unwrap();
        let deferred = post(json!({"op":"probe_dynamic_replace","text":second}));
        assert_eq!(deferred["ok"], false, "{deferred}");
        stop_child(&mut server);
        server = start_workerd(&worker_dir, &persist.0);
        guard.0 = server.id();
        for _ in 0..32 {
            let page = post(json!({"op":"probe_dynamic_supersession_materialize"}));
            assert_ne!(page["ok"], false, "{page}");
            if page["pending"] == false {
                break;
            }
        }
        let mut reopened = 0;
        let mut released = 0;
        for _ in 0..34 {
            let page = post(json!({"op":"probe_dynamic_repair"}));
            assert_eq!(page["copyRemoved"], true, "{page}");
            reopened += page["reopened"].as_u64().unwrap();
            released += page["released"].as_u64().unwrap();
            if page["repairPending"] == false {
                assert_eq!(page["remaining"], 0);
                assert_eq!(page["releasePending"], true);
                break;
            }
        }
        assert_eq!((reopened, released), (62, 2));
        assert_eq!(point(late_id)["state"], "Failed");
        let installed = post(json!({"op":"probe_dynamic_replace","text":second}));
        assert_eq!(installed["epoch"], 5, "{installed}");
        assert_eq!(post(json!({"op":"probe_dynamic_repair"}))["reopened"], 0);
        let outgoing = owner
            .send_chat(
                "post-second-replacement",
                &group,
                "live after successive replacement",
            )
            .await
            .unwrap();
        let seed = post(
            json!({"op":"probe_dynamic_native_output_seed","text":serde_json::to_string(&outgoing).unwrap()}),
        );
        assert_ne!(seed["ok"], false, "{seed}");
        let delivered = post(json!({"op":"probe_dynamic_native_output_project"}));
        assert_eq!(
            delivered["output"]["chats"],
            json!(["live after successive replacement"]),
            "{delivered}"
        );
        println!(
            "phase3_repeat_replacement {}",
            json!({"firstEpoch":3,"secondEpoch":5,
            "reopenedWithRemovedCopy":reopened,"priorReleaseTickets":released,"laterOldOrdinalExcluded":true,"secondSignedRetry":true,"peerDelivered":true})
        );
        drop(guard);
        let _ = server.wait();
        return;
    }
    let tail = post(json!({"op":"probe_dynamic_supersession_replay_tail"}));
    assert_eq!(tail["any"], true, "{tail}");
    assert_eq!(tail["typedExists"], true, "{tail}");
    assert_eq!(tail["typedAbsent"], true, "{tail}");
    assert_eq!(tail["typedIds"], tail["ids"], "{tail}");
    assert_eq!(
        tail["ids"],
        json!([received[64].1, received[65].1]),
        "{tail}"
    );
    assert!(
        tail["trace"]["mdk-message"]["rowsRead"].as_u64().unwrap() <= 3,
        "{tail}"
    );
    if dense > 65 {
        let proof = tail["trace"]["mdk-selector"]["rowsRead"].as_u64().unwrap();
        assert!(proof <= 32, "{tail}");
        let page = post(json!({"op":"probe_dynamic_supersession_materialize"}));
        assert_eq!(page["rows"], 4, "{page}");
        assert_eq!(page["pending"], true);
        println!(
            "phase3_dense_supersession {}",
            json!({"oldRows":dense + 1,"activeTail":2,
            "selectorRows":proof,"payloadRows":tail["trace"]["mdk-message"]["rowsRead"],"firstMaterialization":4,
            "typedSelectors": {"combinedProofRows":tail["combinedTrace"]["mdk-selector"]["rowsRead"],
                "combinedPayloadRows":tail["combinedTrace"]["mdk-message"]["rowsRead"],"absent":tail["typedAbsent"]}})
        );
        drop(guard);
        let _ = server.wait();
        return;
    }
    let mut physical_pages = 0;
    let mut materialized = 0;
    let mut maximum_proof = 0;
    for _ in 0..32 {
        let page = post(json!({"op":"probe_dynamic_supersession_materialize"}));
        maximum_proof =
            maximum_proof.max(page["nodes"].as_u64().unwrap_or_else(|| panic!("{page}")));
        let rows = page["rows"].as_u64().unwrap();
        assert!(rows <= 4);
        materialized += rows;
        physical_pages += 1;
        if page["pending"] == false {
            break;
        }
    }
    let status = post(json!({"op":"probe_dynamic_supersession_status"}));
    assert_eq!(status["pending"], false, "{status}");
    assert_eq!(status["audit"]["count"], 66, "{status}");
    assert_eq!(materialized, 64);
    assert_eq!(point(&synthetic_ids[0])["state"], "Sent");
    assert_eq!(point(&synthetic_ids[1])["state"], "Sent");
    assert_eq!(point(&synthetic_ids[2])["state"], "EpochInvalidated");
    assert_eq!(point(&preserved)["state"], "Processed");
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let mut remaining = 62;
    let mut before = first["before"].as_u64().unwrap();
    let mut reopened = 2;
    let mut released = 0;
    for _ in 0..33 {
        let page = post(json!({"op":"probe_dynamic_repair"}));
        let page_reopened = page["reopened"]
            .as_u64()
            .unwrap_or_else(|| panic!("{page}"));
        let page_released = page["released"]
            .as_u64()
            .unwrap_or_else(|| panic!("{page}"));
        reopened += page_reopened;
        released += page_released;
        remaining -= page_reopened;
        assert_eq!(page["remaining"], remaining, "{page}");
        if page["repairPending"] == false {
            assert_eq!(page["releasePending"], true, "{page}");
            break;
        }
        let next = page["before"].as_u64().unwrap_or_else(|| panic!("{page}"));
        assert!(next < before);
        before = next;
    }
    assert_eq!((reopened, released, remaining), (64, 2, 0));
    let ack = |page: &Value| {
        let revision = page["output"]["revision"].as_i64().unwrap();
        let ack = post(json!({"op":"probe_dynamic_ack","text":revision.to_string()}));
        assert_ne!(ack["ok"], false, "{ack}");
    };
    let mut output = Vec::new();
    for _ in 0..34 {
        let page = post(json!({"op":"probe_dynamic_step"}));
        if page["complete"] == true {
            break;
        }
        let chats = page["output"]["chats"]
            .as_array()
            .unwrap_or_else(|| panic!("{page}"));
        output.extend(chats.iter().cloned());
        ack(&page);
    }
    assert_eq!(
        output,
        (2..66)
            .map(|number| json!(format!("removed interval {number}")))
            .collect::<Vec<_>>()
    );

    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let mut relay = start_relay(&worker_dir);
    let relay_guard = KillProcess(relay.child.id());
    let missing = post(json!({"op":"probe_dynamic_rediscover","text":relay.url}));
    assert_eq!(missing["releasePending"], true, "{missing}");
    assert_eq!(missing["behindCursor"], true, "{missing}");
    assert_eq!(missing["deferred"], true, "{missing}");
    for (number, event) in release_events.iter().enumerate().rev() {
        let id = event["id"].as_str().unwrap();
        let absent = post(json!({"op":"probe_dynamic_point", "text":id}));
        assert_eq!(absent["present"], false, "{absent}");
        publish_value(&worker_dir, &relay.url, &persist.0, event);
        let rediscovered = post(json!({"op":"probe_dynamic_rediscover","text":relay.url}));
        assert_eq!(
            rediscovered["output"]["chats"],
            json!([format!("removed interval {number}")]),
            "{rediscovered}"
        );
        assert_eq!(rediscovered["behindCursor"], true);
        assert_eq!(
            rediscovered["releasePending"],
            number == 1,
            "{rediscovered}"
        );
        let reopened = post(json!({"op":"probe_dynamic_rediscover","text":relay.url}));
        assert_eq!(reopened["reopenedOutput"], true, "{reopened}");
        assert_eq!(reopened["releasePending"], number == 1, "{reopened}");
        ack(&rediscovered);
    }
    assert_eq!(
        post(json!({"op":"probe_dynamic_rediscover","text":relay.url}))["complete"],
        true
    );
    drop(relay_guard);
    let _ = relay.child.wait();
    println!(
        "phase3_replacement_welcome {}",
        json!({"abortedCommit":interrupted,"installed":installed,"abortedRepair":aborted,
            "reopened":reopened,"released":released,"remaining":remaining,"delivered":output.len(),
            "oldestReleasedRediscovered":release_events.len(),"missingBeforeRelayPublication":missing,
            "supersession":{"logicalInvalidations":66,"physicalRows":materialized,"physicalPages":physical_pages,
                "maximumProofNodes":maximum_proof,"audited":status["audit"]["count"],"writeThrough":2}})
    );
    drop(guard);
    let _ = server.wait();
}

#[tokio::test]
#[ignore = "requires the isolated authoritative ledger WASM build"]
async fn authoritative_replay_completes_previously_admitted_large_record() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_workerd(&worker_dir, &persist.0);
    let guard = KillProcess(server.id());
    let native = OfficialRecipient::generate().unwrap();
    let mut package = native.fresh_key_package().await.unwrap();
    package.source = Some(cgka_traits::KeyPackageSource {
        event_id: MessageId::new([42; 32]),
    });
    let seed = post(json!({
        "op":"probe_seed_ledger",
        "text":serde_json::to_string(&(native.public_key_hex(), package)).unwrap()
    }));
    assert_eq!(seed["revision"], 1, "{seed}");
    let group = native
        .join_welcome(serde_json::from_value(seed["welcome"].clone()).unwrap())
        .await
        .unwrap();
    let pending = post(json!({"op":"probe_update_stage"}));
    assert_ne!(pending["ok"], false, "{pending}");
    let large = "m".repeat(60_000);
    let mut sealed = Vec::new();
    for content in [large.as_str(), "ordinary following message"] {
        let native_event = native.send_chat(&group, content).await.unwrap();
        let event = String::from_utf8(native_event.payload).unwrap();
        let result = post(json!({"op":"probe_dynamic_ingest_event","text":event}));
        sealed.push(
            result["trace"]["mdk-message"]["sealedBytesWritten"]
                .as_u64()
                .unwrap_or_else(|| panic!("{result}")),
        );
    }
    assert!(
        sealed[0] > 256 * 1024 && sealed[0] <= 512 * 1024 + 30,
        "{sealed:?}"
    );
    let confirmed = post(json!({"op":"probe_dynamic_confirm"}));
    assert_eq!(confirmed["epochAfter"], 2, "{confirmed}");
    let ack = |page: &Value| {
        let revision = page["output"]["revision"].as_i64().unwrap();
        let result = post(json!({"op":"probe_dynamic_ack","text":revision.to_string()}));
        assert_ne!(result["ok"], false, "{result}");
    };
    let first = post(json!({"op":"probe_dynamic_step"}));
    let recovered = first["output"]["chats"].as_array().unwrap_or_else(|| {
        panic!("qualifying larger row did not make replay progress");
    });
    assert_eq!(recovered.len(), 1);
    assert!(recovered[0].as_str() == Some(large.as_str()));
    assert_eq!(first["workPending"], true);
    assert!(first["trace"].get("protocol-messages").is_none());
    ack(&first);
    let second = post(json!({"op":"probe_dynamic_step"}));
    assert_eq!(
        second["output"]["chats"],
        json!(["ordinary following message"])
    );
    ack(&second);
    let complete = post(json!({"op":"probe_dynamic_step"}));
    assert_eq!(complete["complete"], true, "{complete}");
    println!(
        "phase3_large_replay {}",
        json!({"sealedRecordBytes":sealed[0],
        "ordinaryPageBytes":256 * 1024,"applied":true,"nextInputApplied":true})
    );
    drop(guard);
    let _ = server.wait();
}

#[tokio::test]
#[ignore = "requires the isolated authoritative ledger WASM build"]
async fn authoritative_two_group_replay_isolates_pending_pages() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_workerd(&worker_dir, &persist.0);
    let mut guard = KillProcess(server.id());
    let (native, first, second) = phase3_two_groups().await;
    let call = |op: &str| {
        let reply = post(json!({"op":op}));
        assert_ne!(reply["ok"], false, "{op}: {reply}");
        reply
    };
    call("probe_update_stage");
    call("probe_dynamic_secondary_update_stage");
    let mut last_ordinal = 0;
    let mut first_id = None;
    for number in 0..3 {
        for (group, side, op) in [
            (&first, "first", "probe_dynamic_ingest"),
            (&second, "second", "probe_dynamic_secondary_ingest"),
        ] {
            let input = native
                .send_chat(group, &format!("{side} {number}"))
                .await
                .unwrap();
            if side == "first" && first_id.is_none() {
                first_id = Some(hex::encode(input.id.as_slice()));
            }
            let staged = post(json!({"op":op, "text":serde_json::to_string(&input).unwrap()}));
            let ordinal = staged["ordinal"]
                .as_u64()
                .unwrap_or_else(|| panic!("{staged}"));
            assert!(ordinal > last_ordinal);
            last_ordinal = ordinal;
        }
    }
    let foreign = post(json!({"op":"probe_dynamic_secondary_point","text":first_id.unwrap()}));
    assert_eq!(foreign["ok"], false, "{foreign}");
    assert!(
        foreign["error"]
            .as_str()
            .unwrap_or("")
            .contains("unloaded group"),
        "{foreign}"
    );
    assert_eq!(call("probe_dynamic_confirm")["epochAfter"], 2);
    assert_eq!(call("probe_dynamic_secondary_confirm")["epochAfter"], 2);
    let first_page = call("probe_dynamic_step");
    let second_page = call("probe_dynamic_secondary_step");
    assert_eq!(first_page["output"]["chats"], json!(["first 0", "first 1"]));
    assert_eq!(
        second_page["output"]["chats"],
        json!(["second 0", "second 1"])
    );
    assert!(first_page["trace"].get("protocol-messages").is_none());
    assert!(second_page["trace"].get("protocol-messages").is_none());
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let ack = |op: &str, page: &Value| {
        let revision = page["output"]["revision"].as_i64().unwrap();
        let reply = post(json!({"op":op,"text":revision.to_string()}));
        assert_ne!(reply["ok"], false, "{op}: {reply}");
    };
    for (side, step, ack_op, page) in [
        (
            "first",
            "probe_dynamic_step",
            "probe_dynamic_ack",
            first_page,
        ),
        (
            "second",
            "probe_dynamic_secondary_step",
            "probe_dynamic_secondary_ack",
            second_page,
        ),
    ] {
        let resumed = call(step);
        assert_eq!(resumed["reopenedOutput"], true);
        assert_eq!(resumed["output"], page["output"]);
        ack(ack_op, &resumed);
        let last = call(step);
        assert_eq!(last["output"]["chats"], json!([format!("{side} 2")]));
        ack(ack_op, &last);
        assert_eq!(call(step)["complete"], true);
    }
    let rows = std::env::var("WATCHDOG_PHASE3_HISTORY_ROWS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|rows| (96..=16_384).contains(rows))
        .unwrap_or(96);
    let cold_before = post(json!({"op":"probe_dynamic_cold_send","text":"alert"}));
    assert_ne!(cold_before["ok"], false, "{cold_before}");
    for offset in (0..rows).step_by(64) {
        let amount = (rows - offset).min(64);
        let added = post(json!({"op":"probe_dynamic_secondary_history","text":amount.to_string()}));
        assert_eq!(added["seeded"], amount, "{added}");
    }
    let cold_after = post(json!({"op":"probe_dynamic_cold_send","text":"alert-scale"}));
    assert_ne!(cold_after["ok"], false, "{cold_after}");
    let before_reads = cold_before["trace"]["mdk-message"]["rowsRead"]
        .as_u64()
        .unwrap_or(0);
    let after_reads = cold_after["trace"]["mdk-message"]["rowsRead"]
        .as_u64()
        .unwrap_or(0);
    assert_eq!(after_reads, before_reads);
    assert!(cold_after["trace"].get("protocol-messages").is_none());
    println!(
        "phase3_two_group_replay {}",
        json!({"independentOutputs":true,"sharedAccountArrival":true,"unrelatedTerminalRows":rows,
            "messageReadsBefore":before_reads,"messageReadsAfter":after_reads,
            "coldBefore":cold_before,"coldAfter":cold_after})
    );
    drop(guard);
    let _ = server.wait();
}

async fn phase3_two_groups() -> (
    OfficialRecipient,
    cgka_traits::GroupId,
    cgka_traits::GroupId,
) {
    let native = OfficialRecipient::generate().unwrap();
    let mut one = native.fresh_key_package().await.unwrap();
    let mut two = native.fresh_key_package().await.unwrap();
    for (number, package) in [(44, &mut one), (45, &mut two)] {
        package.source = Some(cgka_traits::KeyPackageSource {
            event_id: MessageId::new([number; 32]),
        });
    }
    let seed = post(json!({
        "op":"probe_seed_two_ledgers",
        "text":serde_json::to_string(&(native.public_key_hex(), [one,two])).unwrap()
    }));
    assert_eq!(seed["revision"], 1, "{seed}");
    let first = native
        .join_welcome(serde_json::from_value(seed["welcome"].clone()).unwrap())
        .await
        .unwrap();
    let second = native
        .join_welcome(serde_json::from_value(seed["secondaryWelcome"].clone()).unwrap())
        .await
        .unwrap();
    assert_ne!(first, second);
    (native, first, second)
}

#[tokio::test]
#[ignore = "requires the isolated authoritative ledger WASM build"]
async fn authoritative_replay_leaves_native_output_in_its_own_group() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_workerd(&worker_dir, &persist.0);
    let mut guard = KillProcess(server.id());
    let (native, first, second) = phase3_two_groups().await;
    let call = |op: &str| {
        let reply = post(json!({"op":op}));
        assert_ne!(reply["ok"], false, "{op}: {reply}");
        reply
    };
    call("probe_update_stage");
    let buffered = native.send_chat(&first, "buffered in A").await.unwrap();
    let buffered = post(
        json!({"op":"probe_dynamic_ingest", "text":serde_json::to_string(&buffered).unwrap()}),
    );
    assert!(buffered["ordinal"].is_u64(), "{buffered}");
    assert_eq!(call("probe_dynamic_confirm")["epochAfter"], 2);
    let b = native
        .send_chat(&second, "native durable output in B")
        .await
        .unwrap();
    let seed = post(
        json!({"op":"probe_dynamic_secondary_native_output_seed", "text":serde_json::to_string(&b).unwrap()}),
    );
    assert!(seed["revision"].is_i64(), "{seed}");
    assert!(seed["output"].is_null());
    assert_eq!(call("probe_dynamic_abort")["rolledBack"], true);

    let a = call("probe_dynamic_step");
    assert_eq!(a["output"]["chats"], json!(["buffered in A"]));
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let b = call("probe_dynamic_secondary_native_output_project");
    assert_eq!(b["output"]["chats"], json!(["native durable output in B"]));
    let result =
        post(json!({"op":"probe_dynamic_secondary_ack", "text":b["revision"].to_string()}));
    assert_ne!(result["ok"], false, "{result}");
    let again = call("probe_dynamic_secondary_native_output_project");
    assert!(again["output"].is_null(), "{again}");
    assert_eq!(call("probe_dynamic_step")["output"], a["output"]);
    drop(guard);
    let _ = server.wait();
}

#[tokio::test]
#[ignore = "requires the isolated authoritative ledger WASM build"]
async fn authoritative_consent_cutover_replaces_newer_copy_and_accepts_fresh_commit() {
    use cgka_traits::message::MessageState;
    use cgka_traits::storage::{GroupStorage, MessageStorage};
    use cgka_traits::{EpochId, MemberId, SendIntent};
    use marmot_worker_runtime::{message_content, MessageContent, Session};

    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let freeze_key: [u8; 32] = hex::decode(
        std::fs::read_to_string(worker_dir.join(".dev.vars"))
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("MARMOT_STORAGE_KEY="))
            .unwrap(),
    )
    .unwrap()
    .try_into()
    .unwrap();
    let persist = TestDirectory::new();
    let mut server = start_workerd(&worker_dir, &persist.0);
    let mut guard = KillProcess(server.id());
    let owner = Session::generate().unwrap();
    let member = Session::generate().unwrap();
    let relays = vec!["wss://relay.example".to_owned()];
    owner
        .configure(SENDER, &member.public_key_hex(), &relays, false)
        .unwrap();
    member
        .configure(SENDER, &owner.public_key_hex(), &relays, false)
        .unwrap();
    let mut founding_package = member.fresh_key_package().await.unwrap();
    founding_package.source = Some(KeyPackageSource {
        event_id: MessageId::new([74; 32]),
    });
    let (group, mut welcomes) = owner
        .create_group("welcome", "consent fixture", vec![founding_package], relays)
        .await
        .unwrap();
    member.join_welcome(welcomes.pop().unwrap()).await.unwrap();
    let app = owner
        .send_chat("historical", &group, "historic application")
        .await
        .unwrap();
    assert_eq!(member.ingest(app).await.unwrap(), ["historic application"]);
    let preserved = member
        .storage()
        .list_messages(&group, EpochId(0))
        .unwrap()
        .into_iter()
        .find(|row| {
            row.state == MessageState::Processed
                && message_content(row).0 == MessageContent::Application
        })
        .unwrap();
    let member_id = MemberId::new(hex::decode(member.public_key_hex()).unwrap());
    owner
        .probe_evolve_membership(SendIntent::RemoveMembers {
            group_id: group.clone(),
            members: vec![member_id],
        })
        .await
        .unwrap();
    let mut rejoin_package = member.fresh_key_package().await.unwrap();
    rejoin_package.source = Some(KeyPackageSource {
        event_id: MessageId::new([75; 32]),
    });
    let (_, mut welcomes) = owner
        .probe_evolve_membership(SendIntent::Invite {
            group_id: group.clone(),
            key_packages: vec![rejoin_package],
            initial_admins: Vec::new(),
        })
        .await
        .unwrap();
    let welcome = welcomes.pop().unwrap();
    for _ in 0..4 {
        member
            .probe_evolve_membership(SendIntent::SelfUpdate {
                group_id: group.clone(),
            })
            .await
            .unwrap();
    }
    let old = member.storage().get_group(&group).unwrap();
    assert_eq!(old.epoch.0, 5);
    assert!(!old.removed);
    let mut old_ids = Vec::new();
    for row in member.storage().list_messages(&group, EpochId(0)).unwrap() {
        let (kind, epoch) = message_content(&row);
        if kind == MessageContent::Commit && [2, 3, 4].contains(&epoch) {
            member
                .storage()
                .update_message_state(&row.id, MessageState::Sent)
                .unwrap();
            old_ids.push((hex::encode(row.id.as_slice()), epoch));
        }
    }
    assert_eq!(
        old_ids.iter().map(|(_, epoch)| *epoch).collect::<Vec<_>>(),
        [2, 3, 4]
    );
    let source = member.seal_protocol_state(&freeze_key, SENDER).unwrap();
    let call = |op: &str, input: Option<String>| {
        let reply = post(json!({"op":op,"text":input}));
        assert_ne!(reply["ok"], false, "{op}: {reply}");
        reply
    };
    let seed = call(
        "probe_seed_rejoin",
        Some(
            json!({"sealed_hex":hex::encode(&source),
        "account":member.public_key_hex(),"group":group})
            .to_string(),
        ),
    );
    assert_eq!(seed["epoch"], 5);
    let offered = call(
        "probe_dynamic_consent_offer",
        Some(serde_json::to_string(&welcome).unwrap()),
    );
    let token: Vec<u8> = serde_json::from_value(offered["result"]["token"].clone()).unwrap();
    let bad = post(
        json!({"op":"probe_dynamic_consent_install", "text":serde_json::to_string(&(&welcome.id, vec![0u8;32])).unwrap()}),
    );
    assert_eq!(bad["ok"], false);
    let consent = serde_json::to_string(&(&welcome.id, &token)).unwrap();
    let aborted = call("probe_dynamic_consent_abort", Some(consent.clone()));
    assert_eq!(aborted["revision"], offered["revision"]);
    assert_eq!(aborted["rolledBack"], true);
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let installed = call("probe_dynamic_consent_install", Some(consent));
    assert_eq!(installed["epoch"], 3, "{installed}");
    assert_eq!(installed["supersessionPending"], true);
    assert_eq!(installed["repairPending"], false);
    let point = |id: &str| call("probe_dynamic_point", Some(id.to_owned()));
    for (id, _) in &old_ids {
        assert_eq!(point(id)["state"], "EpochInvalidated");
    }
    assert_eq!(
        point(&hex::encode(preserved.id.as_slice()))["state"],
        "Processed"
    );
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let (fresh, _) = owner
        .probe_evolve_membership(SendIntent::SelfUpdate {
            group_id: group.clone(),
        })
        .await
        .unwrap();
    let converged = call(
        "probe_dynamic_consent_converge",
        Some(serde_json::to_string(&fresh).unwrap()),
    );
    assert_eq!(converged["result"]["epoch"], 4, "{converged}");
    for _ in 0..4 {
        if call("probe_dynamic_supersession_materialize", None)["pending"] == false {
            break;
        }
    }
    let status = call("probe_dynamic_supersession_status", None);
    assert_eq!(status["pending"], false, "{status}");
    assert_eq!(status["audit"]["discardFork"], true);
    assert_eq!(status["audit"]["count"], 3);
    for (id, _) in &old_ids {
        assert_eq!(point(id)["state"], "EpochInvalidated");
    }
    println!(
        "phase3_explicit_consent_cutover {}",
        json!({"before":5,"installed":3,"postCutover":4,
        "retired":old_ids.len(),"auditCount":status["audit"]["count"],"staleRefused":true,"restart":true})
    );
    drop(guard);
    let _ = server.wait();
}

#[tokio::test]
#[ignore = "requires the isolated authoritative ledger WASM build"]
async fn authoritative_exact_raw_recovery_transfers_to_replay_atomically() {
    phase3_recovery_through_sync(false).await;
}

#[tokio::test]
#[ignore = "requires the isolated authoritative ledger WASM build"]
async fn authoritative_ordinary_watchdog_sync_wins_exact_recovery_race() {
    phase3_recovery_through_sync(true).await;
}

async fn phase3_recovery_through_sync(ordinary_wins: bool) {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_workerd(&worker_dir, &persist.0);
    let mut guard = KillProcess(server.id());
    let native = OfficialRecipient::generate().unwrap();
    let mut package = native.fresh_key_package().await.unwrap();
    package.source = Some(KeyPackageSource {
        event_id: MessageId::new([84; 32]),
    });
    let call = |op: &str, input: Option<String>| {
        let reply = post(json!({"op":op,"text":input}));
        assert_ne!(reply["ok"], false, "{op}: {reply}");
        reply
    };
    let initial = call(
        "probe_seed_ledger",
        Some(serde_json::to_string(&(native.public_key_hex(), package)).unwrap()),
    );
    let group = native
        .join_welcome(serde_json::from_value(initial["welcome"].clone()).unwrap())
        .await
        .unwrap();
    call("probe_update_stage", None);
    let input = native
        .send_chat(&group, "released input settles once")
        .await
        .unwrap();
    let raw: Value = serde_json::from_slice(&input.payload).unwrap();
    let id = hex::encode(input.id.as_slice());
    let staged = call(
        "probe_dynamic_ingest",
        Some(serde_json::to_string(&input).unwrap()),
    );
    let ordinal = staged["ordinal"].to_string();
    call("probe_dynamic_fixture_refuse", Some(ordinal.clone()));
    let release = if ordinary_wins {
        "probe_dynamic_fixture_release_keep_cursor"
    } else {
        "probe_dynamic_fixture_release"
    };
    let released = call(release, Some(ordinal));
    assert_eq!(released["releasePending"], true);

    let mut relay = start_relay(&worker_dir);
    let relay_guard = KillProcess(relay.child.id());
    let sync = |url: &str| {
        let result = post(json!({"op":"sync","relays":[url]}));
        assert_eq!(result["ok"], true, "{result}");
        result
    };
    let recovery_page = |response: &Value| {
        response["pages"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|page| page.get("recovery"))
            .cloned()
            .unwrap_or_else(|| panic!("{response}"))
    };
    let missing = recovery_page(&sync(&relay.url));
    assert_eq!(missing["revision"], released["revision"]);
    assert_eq!(missing["releasePending"], true);
    publish_value(&worker_dir, &relay.url, &persist.0, &raw);
    if !ordinary_wins {
        let aborted = call("probe_dynamic_rediscover_abort", Some(relay.url.clone()));
        assert_eq!(aborted["revision"], released["revision"], "{aborted}");
        assert_eq!(aborted["rolledBack"], true);
    }
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    assert_eq!(
        call("probe_dynamic_point", Some(id.clone()))["present"],
        false
    );
    let synced = sync(&relay.url);
    let transferred = recovery_page(&synced);
    if ordinary_wins {
        let pages = synced["pages"].as_array().unwrap();
        assert_eq!(transferred["complete"], true, "{synced}");
        assert!(
            pages
                .iter()
                .any(|page| page["ordinaryRetiredTicket"] == true && page["rawReplayOwns"] == true),
            "{synced}"
        );
    } else {
        assert_eq!(transferred["rawReplayOwns"], true, "{transferred}");
        assert_eq!(transferred["behindCursor"], true, "{transferred}");
        assert_eq!(transferred["releasePending"], false);
        assert!(transferred["disposition"].get("Buffered").is_some());
        assert!(transferred["output"].is_null());
    }
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    assert_eq!(
        call("probe_dynamic_point", Some(id.clone()))["present"],
        true
    );
    let owner = call("probe_dynamic_replay_owner", None);
    assert_eq!(owner["replayOwns"], true);
    assert_eq!(owner["releasePending"], false);
    drop(relay_guard);
    let _ = relay.child.wait();
    assert_eq!(call("probe_dynamic_confirm", None)["epochAfter"], 2);
    let replayed = call("probe_dynamic_step", None);
    assert_eq!(
        replayed["output"]["chats"],
        json!(["released input settles once"])
    );
    call(
        "probe_dynamic_ack",
        Some(replayed["output"]["revision"].to_string()),
    );
    assert_eq!(call("probe_dynamic_step", None)["complete"], true);
    assert_eq!(
        call("probe_dynamic_point", Some(id))["processedTransport"],
        true
    );
    println!(
        "phase3_raw_recovery_handoff {}",
        json!({"ordinaryWon":ordinary_wins,"realSyncDispatch":true,"abortPreservesTicket":!ordinary_wins,
        "restartPreservesOwner":true,"canonicalSettlements":1,"needsRelayAfterHandoff":false})
    );
    drop(guard);
    let _ = server.wait();
}
