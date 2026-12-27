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
        "op":"probe_seed",
        "text":serde_json::to_string(&(native.public_key_hex(), package)).unwrap()
    }));
    assert_eq!(seed["revision"], 1, "{seed}");
    let group = native
        .join_welcome(serde_json::from_value(seed["welcome"].clone()).unwrap())
        .await
        .unwrap();
    call("probe_update_stage");
    let mut relay_event = None;
    for index in 0..7 {
        let message = native
            .send_chat(&group, &format!("actual buffered {index}"))
            .await
            .unwrap();
        if index == 5 {
            relay_event = Some(serde_json::from_slice::<Value>(&message.payload).unwrap());
        }
        let buffer = post(
            json!({"op":"probe_dynamic_ingest","text":serde_json::to_string(&message).unwrap()}),
        );
        assert_eq!(buffer["ordinal"], index + 1, "{buffer}");
    }
    let refused = post(json!({"op":"probe_dynamic_fixture_refuse","text":"1"}));
    assert_eq!(refused["state"], "Failed", "{refused}");
    let refused_suffix = post(json!({"op":"probe_dynamic_fixture_refuse","text":"6"}));
    assert_eq!(refused_suffix["state"], "Failed", "{refused_suffix}");
    let idle_input = post(json!({"op":"probe_dynamic_fixture_refuse","text":"7"}));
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
    assert_eq!(first["trace"]["mdk-message"]["rowsRead"], 4, "{first}");
    assert_eq!(first["calls"]["buffered_replay_page"], 1);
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
    let reopened_older = post(json!({"op":"probe_dynamic_fixture_reopen","text":"1"}));
    assert_eq!(reopened_older["state"], "Retryable", "{reopened_older}");
    assert_eq!(reopened_older["calls"]["refused_raw_repair_page"], 1);
    let release = post(json!({"op":"probe_dynamic_fixture_release","text":"6"}));
    assert_eq!(release["releasePending"], true, "{release}");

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
    assert_eq!(complete["complete"], true);
    assert!(complete["trace"].get("protocol-group").is_none());
    let restored_while_idle = post(json!({"op":"probe_dynamic_fixture_reopen","text":"7"}));
    assert_eq!(
        restored_while_idle["state"], "Retryable",
        "{restored_while_idle}"
    );
    let from_idle = call("probe_dynamic_step");
    assert_eq!(from_idle["output"]["chats"], json!(["actual buffered 6"]));
    acknowledge(&from_idle);
    let complete = call("probe_dynamic_step");
    assert_eq!(complete["complete"], true);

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
    assert_eq!(found["output"]["chats"], json!(["actual buffered 5"]));
    assert_eq!(found["releasePending"], false);
    let resumed = post(json!({"op":"probe_dynamic_rediscover","text":relay.url}));
    assert_eq!(resumed["reopenedOutput"], true);
    assert_eq!(resumed["output"], found["output"]);
    acknowledge(&found);

    assert_eq!(
        post(json!({"op":"probe_dynamic_rediscover","text":relay.url}))["complete"],
        true
    );
    drop(relay_guard);
    let _ = relay.child.wait();

    println!(
        "phase3_mdk_buffered_replay {}",
        json!({
            "pages":[first,second,third],"reopened":recovered,"abortedPage":aborted_page,"complete":complete,"olderBecameEligible":true,"idleWake":from_idle,"rediscovery":found,"missingBeforePublication":missing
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
    use cgka_traits::message::MessageState;
    use cgka_traits::storage::{GroupStorage, MessageStorage};
    use cgka_traits::{MemberId, SendIntent};
    use marmot_worker_runtime::Session;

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
    for number in 0..5 {
        let chat = owner
            .send_chat(
                &format!("during-removal-{number}"),
                &group,
                &format!("removed interval {number}"),
            )
            .await
            .unwrap();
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
    let source = member.seal_protocol_state(&freeze_key, SENDER).unwrap();
    let initial = post(json!({
        "op":"probe_seed_removed",
        "text":json!({"sealed":source,"account":member.public_key_hex(),"group":group}).to_string()
    }));
    assert_eq!(initial["revision"], 1, "{initial}");
    assert_eq!(initial["removed"], true);
    let interrupted = post(json!({"op":"probe_dynamic_replace_abort","text":payload}));
    assert_eq!(interrupted["rolledBack"], true, "{interrupted}");
    assert_eq!(interrupted["revision"], 1);
    let installed = post(json!({"op":"probe_dynamic_replace","text":payload}));
    assert_eq!(installed["repairPending"], true, "{installed}");
    assert_eq!(installed["revision"], 2);
    assert!(installed["epoch"].as_u64().unwrap() > removed.epoch.0);
    assert_eq!(installed["floor"], removed.epoch.0);
    assert_eq!(
        post(json!({"op":"probe_dynamic_step"}))["repairPending"],
        true
    );
    let aborted = post(json!({"op":"probe_dynamic_repair_abort"}));
    assert_eq!(aborted["rolledBack"], true, "{aborted}");
    assert_eq!(aborted["revision"], 2);
    let first = post(json!({"op":"probe_dynamic_repair"}));
    assert_eq!(first["remaining"], 62, "{first}");
    assert_eq!(first["reopened"], 2);
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let second = post(json!({"op":"probe_dynamic_repair"}));
    assert_eq!(second["remaining"], 60, "{second}");
    assert_eq!(second["reopened"], 2);
    assert!(second["before"].as_u64().unwrap() < first["before"].as_u64().unwrap());
    let third = post(json!({"op":"probe_dynamic_repair"}));
    assert_eq!(third["remaining"], 59, "{third}");
    assert_eq!(third["reopened"], 1);
    assert_eq!(third["repairPending"], false);
    let mut output = Vec::new();
    for _ in 0..3 {
        let page = post(json!({"op":"probe_dynamic_step"}));
        let chats = page["output"]["chats"]
            .as_array()
            .unwrap_or_else(|| panic!("{page}"));
        output.extend(chats.iter().cloned());
        let token = page["output"]["revision"].as_i64().unwrap().to_string();
        let ack = post(json!({"op":"probe_dynamic_ack","text":token}));
        assert_ne!(ack["ok"], false, "{ack}");
    }
    assert_eq!(
        output,
        (0..5)
            .map(|number| json!(format!("removed interval {number}")))
            .collect::<Vec<_>>()
    );
    assert_eq!(post(json!({"op":"probe_dynamic_step"}))["complete"], true);
    println!(
        "phase3_replacement_welcome {}",
        json!({"abortedCommit":interrupted,"installed":installed,"abortedRepair":aborted,"orderedRepair":[first,second,third],"delivered":output.len()})
    );
    drop(guard);
    let _ = server.wait();
}
