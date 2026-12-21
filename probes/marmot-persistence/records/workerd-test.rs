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
    assert_eq!(step("probe_seed")["revision"], 1);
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
        "fixture-peer",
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
    assert_eq!(step("probe_peer")["received"], true);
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
