#[tokio::test]
#[ignore = "isolated prototype requires a locally built worker"]
async fn granular_records_in_workerd_survive_restart_and_reject_corruption() {
    let _standalone = choose_standalone_port();
    let worker_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../worker");
    write_dev_vars(&worker_dir);
    let persist = TestDirectory::new();
    let mut server = start_workerd(&worker_dir, &persist.0);
    let mut guard = KillProcess(server.id());
    let step = |op| {
        let result = post(json!({"op": op}));
        assert_ne!(result["ok"], false, "{result}");
        println!("{op} {result}");
        result
    };
    let native = OfficialRecipient::generate().expect("native peer");
    let mut package = native.fresh_key_package().await.expect("native package");
    package.source = Some(cgka_traits::KeyPackageSource {
        event_id: MessageId::new([7; 32]),
    });
    let seed = post(json!({
        "op": "probe_seed",
        "text": serde_json::to_string(&(native.public_key_hex(), package)).unwrap(),
    }));
    assert_eq!(seed["revision"], 1, "{seed}");
    let group = native
        .join_welcome(serde_json::from_value(seed["welcome"].clone()).unwrap())
        .await
        .unwrap();
    let first = step("probe_read");
    assert!(first["mlsEntries"].as_u64().unwrap() > 0);
    assert_eq!(first["trace"]["protocol-group"]["rowsRead"], 1);
    let aborted = step("probe_interrupt");
    assert_eq!(aborted["rolledBack"], true);
    assert_eq!(aborted["hooksRun"], 0);
    assert_eq!(step("probe_read")["revision"], 1);
    let sent = step("probe_send");
    assert_eq!(sent["mlsChanged"], true);
    assert_eq!(sent["hooksRun"], 1);
    assert!(
        sent["trace"]["mls-item"]["rowsWritten"].as_u64().unwrap()
            < first["mlsEntries"].as_u64().unwrap()
    );
    let before = step("probe_receipt");
    assert_eq!(before["receipt"]["accepted"], false);
    let ack = step("probe_ack");
    assert_eq!(ack["receipt"]["accepted"], true);
    for family in [
        "protocol-account",
        "protocol-group",
        "protocol-mls",
        "mls-item",
        "protocol-messages",
    ] {
        assert!(ack["trace"].get(family).is_none(), "{ack}");
    }
    assert_eq!(ack["trace"]["authority"]["rowsWritten"], 1);
    assert_eq!(ack["trace"]["receipt"]["rowsWritten"], 1);
    assert_eq!(ack["trace"]["prepared"]["rowsWritten"], 0);
    assert_eq!(ack["preparedDigest"], before["preparedDigest"]);
    let faults = step("probe_faults");
    assert!(faults["rows"]
        .as_object()
        .unwrap()
        .values()
        .all(|value| *value == true));
    for key in [
        "expectedAbsence",
        "orphan",
        "boundedBlob",
        "incompleteGeneration",
        "wrongGeneration",
        "wrongFamily",
        "wrongIdentity",
        "wrongFormat",
        "wrongRevision",
        "crossAccount",
        "crossProject",
        "staleWriter",
    ] {
        assert_eq!(faults[key], true, "{faults}");
    }
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    assert_eq!(step("probe_read")["revision"], 3);
    let reopened = step("probe_receipt");
    assert_eq!(reopened["receipt"]["accepted"], true);
    assert_eq!(reopened["preparedDigest"], before["preparedDigest"]);
    let message = post(json!({"op": "probe_peer_message"}));
    assert_eq!(
        native
            .ingest(serde_json::from_value(message["message"].clone()).unwrap())
            .await
            .unwrap(),
        ["synthetic notification"]
    );
    let blocked = step("probe_unloaded_send");
    assert_eq!(blocked["blocked"], true);
    assert!(blocked["calls"]["list_messages"].as_u64().unwrap() >= 1);
    assert!(blocked["trace"].get("protocol-messages").is_none());
    assert_eq!(step("probe_read")["revision"], 3);
    let recovered = step("probe_unloaded_hydrate");
    assert_eq!(recovered["nominalEngineHydration"], true);
    assert_eq!(recovered["blocked"], true);
    assert!(recovered["trace"]
        .as_object()
        .unwrap()
        .values()
        .all(|family| family["rowsWritten"] == 0));
    assert_eq!(step("probe_read")["revision"], 3);
    assert!(native.project_chat(&group).is_ok());
    let mut inputs = Vec::new();
    for number in 0..5 {
        inputs.push(
            native
                .send_chat(&group, &format!("replay {number}"))
                .await
                .unwrap(),
        );
    }
    let planned =
        post(json!({"op":"probe_replay_seed","text":serde_json::to_string(&inputs).unwrap()}));
    assert_eq!(planned["count"], 5, "{planned}");
    let refusal = step("probe_replay_faults");
    let refused = refusal["refused"].as_array().unwrap();
    assert_eq!(refused.len(), 7);
    assert!(refused.iter().all(|case| case[1] == true));
    let interrupted = step("probe_replay_abort");
    assert_eq!(interrupted["rolledBack"], true);
    assert_eq!(interrupted["revision"], planned["revision"]);
    let batch1 = step("probe_replay_step");
    assert_eq!(batch1["count"], 2);
    assert_eq!(batch1["output"]["chats"], json!(["replay 0", "replay 1"]));
    assert_eq!(batch1["trace"]["probe-replay-page"]["rowsRead"], 1);
    // Lose the response authority and resume from a fresh process. The
    // committed output must remain available until its exact token is acked.
    stop_child(&mut server);
    server = start_workerd(&worker_dir, &persist.0);
    guard.0 = server.id();
    let recovered_output = step("probe_replay_step");
    assert_eq!(recovered_output["revision"], batch1["revision"]);
    assert_eq!(recovered_output["output"], batch1["output"]);
    assert_eq!(recovered_output["reopenedOutput"], true);
    assert!(recovered_output["trace"].get("protocol-mls").is_none());
    let stale = post(json!({"op":"probe_replay_ack","text":"stale-token"}));
    assert_eq!(stale["error"], "stale replay acknowledgement");
    let acknowledge = |batch: &Value| {
        let response = post(json!({"op":"probe_replay_ack","text":batch["output"]["token"]}));
        assert_eq!(response["cursor"], batch["cursor"], "{response}");
    };
    acknowledge(&batch1);
    let batch2 = step("probe_replay_step");
    assert_eq!(batch2["output"]["chats"], json!(["replay 2", "replay 3"]));
    acknowledge(&batch2);
    let batch3 = step("probe_replay_step");
    assert_eq!(batch3["output"]["chats"], json!(["replay 4"]));
    acknowledge(&batch3);
    let reached_end = step("probe_replay_step");
    assert_eq!(reached_end["complete"], true);
    assert_eq!(reached_end["cursor"], 5);
    assert!(reached_end["trace"].get("protocol-mls").is_none());

    let staged = step("probe_update_stage");
    assert_eq!(staged["epochBefore"], staged["epochAfter"]);
    assert_eq!(step("probe_update_abort")["rolledBack"], true);
    assert_eq!(step("probe_read")["epoch"], staged["epochBefore"]);
    assert_eq!(step("probe_update_receipt")["receipt"]["accepted"], false);
    let confirmed = step("probe_update_confirm");
    assert_eq!(
        confirmed["epochAfter"].as_u64().unwrap(),
        staged["epochBefore"].as_u64().unwrap() + 1
    );
    assert!(
        confirmed["trace"]["mls-item"]["rowsWritten"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(confirmed["trace"].get("prepared").unwrap()["rowsWritten"] == 0);
    assert_eq!(step("probe_read")["epoch"], confirmed["epochAfter"]);
    assert_eq!(step("probe_update_receipt")["receipt"]["accepted"], true);
    drop(guard);
    let _ = server.wait();
}

#[tokio::test]
async fn pinned_native_history_lookups_and_chat_beyond_snapshot_limit() {
    use cgka_traits::message::{MessageRecord, MessageState, StoredMessagePayload};
    use cgka_traits::storage::{MessageStorage, StorageProvider};
    use cgka_traits::{EpochId, GroupId};
    use marmot_worker_runtime::Session;

    let native = OfficialRecipient::generate().unwrap();
    let relays = vec!["wss://relay.example".to_owned()];
    let mut fixtures = Vec::new();
    for number in [1u8, 2] {
        let sender = Session::generate().unwrap();
        sender
            .configure(
                &format!("phase3-native-{number}"),
                &native.public_key_hex(),
                &relays,
                false,
            )
            .unwrap();
        let mut package = native.fresh_key_package().await.unwrap();
        package.source = Some(KeyPackageSource {
            event_id: MessageId::new([number; 32]),
        });
        let (group, mut welcomes) = sender
            .create_group(
                &format!("native-welcome-{number}"),
                "phase3-native",
                vec![package],
                relays.clone(),
            )
            .await
            .unwrap();
        assert_eq!(
            native.join_welcome(welcomes.pop().unwrap()).await.unwrap(),
            group
        );
        fixtures.push((sender, group));
    }
    let mut application_rows = Vec::new();
    for (number, (sender, group)) in fixtures.iter().enumerate() {
        let chat = sender
            .send_chat(&format!("fixture-{number}"), group, "fixture inbound")
            .await
            .unwrap();
        assert_eq!(native.ingest(chat).await.unwrap(), ["fixture inbound"]);
        let chat = native.send_chat(group, "fixture outbound").await.unwrap();
        assert_eq!(sender.ingest(chat).await.unwrap(), ["fixture outbound"]);
        let sample = |state| {
            native
                .storage()
                .list_messages_in_states(group, &[state], EpochId(0))
                .unwrap()
                .into_iter()
                .find(|row| {
                    let Ok(payload) = StoredMessagePayload::decode(&row.payload) else {
                        return false;
                    };
                    let Some(message) = payload.as_openmls_wire() else {
                        return false;
                    };
                    cgka_engine::openmls_projection::project_mls_message(&message.payload)
                        .is_ok_and(|projection| {
                            projection.kind
                                == cgka_engine::openmls_projection::OpenMlsContentKind::Application
                        })
                })
                .expect("native storage must contain the application row")
        };
        application_rows.push([sample(MessageState::Sent), sample(MessageState::Processed)]);
    }
    let (sender, selected) = &fixtures[0];
    let (_, unrelated) = &fixtures[1];
    let mut selected_count = 0u32;
    let mut unrelated_count = 0u32;
    let seed_batch =
        |scope: &GroupId, fixture_rows: &[MessageRecord; 2], group_number, from, through| {
            native
                .storage()
                .with_transaction(|store| -> cgka_traits::StorageResult<()> {
                    for index in from..through {
                        let mut id = vec![group_number; 28];
                        id.extend_from_slice(&u32::to_be_bytes(index));
                        let id = MessageId::new(id);
                        let disposition = index % 3;
                        if disposition < 2 {
                            // Duplicate the representation and classification from
                            // real application rows as retained storage. This does
                            // not simulate distinct decrypted message histories.
                            let mut row = fixture_rows[disposition as usize].clone();
                            row.id = id;
                            store.put_message(&row)?;
                            continue;
                        }
                        let message = TransportMessage {
                            id: id.clone(),
                            envelope: TransportEnvelope::GroupMessage {
                                transport_group_id: vec![group_number; 32],
                            },
                            payload: index.to_be_bytes().repeat(64),
                            timestamp: cgka_traits::Timestamp(u64::from(index) + 1),
                            causal_deps: Vec::new(),
                            source: cgka_traits::TransportSource("phase3-native-fixture".into()),
                        };
                        store.put_message(&MessageRecord {
                            id,
                            group_id: scope.clone(),
                            epoch: EpochId(0),
                            state: MessageState::Failed,
                            payload: StoredMessagePayload::RawTransport(message)
                                .encode()
                                .unwrap(),
                            deferred_peel: None,
                        })?;
                    }
                    Ok(())
                })
                .unwrap();
        };
    for (selected_target, unrelated_target) in [
        (0, 0),
        (64, 0),
        (1_024, 0),
        (4_096, 0),
        (16_384, 0),
        (16_384, 16_384),
    ] {
        seed_batch(
            selected,
            &application_rows[0],
            17,
            selected_count,
            selected_target,
        );
        seed_batch(
            unrelated,
            &application_rows[1],
            18,
            unrelated_count,
            unrelated_target,
        );
        selected_count = selected_target;
        unrelated_count = unrelated_target;
        let mut selected_rows = 0;
        let mut selected_payload = 0;
        let mut lookup_us = Vec::new();
        let mut audit_us = Vec::new();
        let mut send_us = Vec::new();
        for sample in 0..8 {
            let start = Instant::now();
            let ledger = native
                .storage()
                .list_messages(selected, EpochId(0))
                .unwrap();
            audit_us.push(start.elapsed().as_micros());
            selected_rows = ledger.len();
            selected_payload = ledger
                .iter()
                .map(|record| record.payload.len())
                .sum::<usize>();
            let start = Instant::now();
            if selected_target > 0 {
                let mut id = vec![17; 28];
                id.extend_from_slice(&(selected_target - 1).to_be_bytes());
                let record = native.storage().get_message(&MessageId::new(id)).unwrap();
                assert_eq!(record.group_id, *selected);
                assert_eq!(
                    record.state,
                    [
                        MessageState::Sent,
                        MessageState::Processed,
                        MessageState::Failed
                    ][((selected_target - 1) % 3) as usize]
                );
            }
            lookup_us.push(start.elapsed().as_micros());
            let text = format!("selected-{selected_target}-unrelated-{unrelated_target}-{sample}");
            let start = Instant::now();
            let message = native.send_chat(selected, &text).await.unwrap();
            send_us.push(start.elapsed().as_micros());
            assert_eq!(sender.ingest(message).await.unwrap(), [text]);
        }
        assert!(selected_rows >= selected_target as usize);
        println!(
            "phase3_native_scaling {}",
            json!({
                "selectedFixtureRows": selected_target, "unrelatedFixtureRows": unrelated_target,
                "selectedLedgerRows": selected_rows, "selectedLedgerPayloadBytes": selected_payload,
                "pointLookupUs": if selected_target > 0 { Some(lookup_us) } else { None },
                "completeLedgerQueryUs": audit_us, "coldSendUs": send_us,
            })
        );
    }
}
