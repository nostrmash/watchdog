//! Scheduler-driven work for the inactive scoped provider. The caller takes
//! the existing D1 sync lease. A DO request claims only its current SQLite
//! authority and commits one output or replay action.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action { Output, Replay, Custody, Supersession, Repair, Drain, Image, RestoreImage, CollectImage, Receipt }

pub(super) const PROOF: &str = "retained_recovery_selector";
pub(super) const PROOF_LIMIT: usize = 25 * 1024;

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(super) enum SelectorWork {
    Replay(u64),
    Repair(u64),
    Custody(String),
    Inbox { target: String, event: String },
    Receipt(ReceiptWork),
}

/// One verified relay acceptance awaiting the canonical receipt transaction.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in super::super) struct ReceiptWork {
    pub(in super::super) operation: String,
    pub(in super::super) event: String,
    pub(in super::super) destination: String,
    pub(in super::super) attempt: String,
    pub(in super::super) reason: String,
}

pub(super) const RECEIPT_PREFIX: &str = "receipt/";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Checkpoint {
    pub(super) work: SelectorWork,
    pub(super) proof: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) seed: Option<super::super::live_messages::ConvergenceSeed>,
}

impl Checkpoint {
    pub(super) fn record_limit(&self) -> usize {
        if self.seed.is_some() { RECORD_LIMIT } else { PROOF_LIMIT }
    }
}

pub(super) fn proof_key(store: &Store<'_>, owner: &str) -> Result<String> {
    store.cipher.operation_key(&format!("recovery-selector/{owner}")).map_err(|_| corrupt())
}

fn persist_selector_progress(
    mut scope: ScopedAccount<'_>, reader: &super::super::live_messages::Reader,
    owner: &str, work: SelectorWork,
) -> Result<Option<Value>> {
    let Some(progress) = reader.pending_selectors()? else { return Ok(None) };
    reader.collect(&mut scope.store.trace);
    let proof = progress["selectorContinuation"].as_str().ok_or_else(corrupt)?.to_owned();
    let live = live::Root::open(&mut scope)?;
    // Keep the native projections with their exact recovery owner. The
    // generic selector token still has its original small limit.
    let checkpoint = Checkpoint {work, proof, seed: reader.take_convergence_seed()};
    let committed = scope.commit_protocol_change(None, None, None,
        Some(ProtocolWrite::Live(LiveWrite(LiveChange::RecoveryProof(live, owner.to_owned(), checkpoint)))));
    match committed {
        Ok(trace) => Ok(Some(json!({"state":"selector_pending","reads":trace.record_reads,"writes":trace.records_written,
            "readBytes":trace.payload_read,"writtenBytes":trace.payload_written,
            "examinedThrough":progress["examinedThrough"],"selectorNodes":progress["selectorNodes"],
            "convergenceSeed":progress["convergenceSeed"],"matchedRows":progress["matchedRows"],
            "checkpointBytes":trace.write_bytes_by_family.get(PROOF).copied().unwrap_or(0)}))),
        Err(error) if recovery_refused(&error) => Ok(Some(json!({"state":"resource_refused","skip":owner}))),
        Err(error) => Err(error),
    }
}


pub(in crate::durable) async fn recover(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    row: &Row,
    command: &Command,
) -> Result<Value> {
    let qualification = command.message.as_ref().filter(|_| !cfg!(marmot_compatible_reader));
    let mut scope = open_scope(sql, key, project, row)?;
    let live = live::Root::open(&mut scope)?;
    let excluded = recovery_exclusions(command)?;
    let metadata = sync_metadata(&mut scope, command)?;
    if metadata.binding.project_id != project {
        return Err("project identity mismatch".into());
    }
    let parked = live.replay.values().filter(|pass| pass.parked).count();
    let Some((tag, action)) = live.recovery_work(&excluded, &metadata.removed_copies) else {
        return Ok(json!({"state":if parked == 0 {"idle"} else {"parked"}}));
    };
    if tag == ACCOUNT && action == Action::Custody {
        return recover_inbox(sql, key, project, row, scope, live).await;
    }
    let group = parse_group_hex(tag)?;
    let tag = tag.to_owned();
    if action == Action::Receipt {
        let owner = format!("{RECEIPT_PREFIX}{tag}");
        let checkpoint = live.recovery_proof(&mut scope.store, &owner)?.ok_or_else(corrupt)?;
        let SelectorWork::Receipt(receipt) = checkpoint.work else { return Err(corrupt()) };
        let result = mutate_open_attempt(
            scope, &receipt.operation, AttemptIdentity { event: &receipt.event, id: &receipt.attempt, destination: &receipt.destination },
            AttemptMutation::Receipt { outcome: "relay_accepted", reason: &receipt.reason }, false, None, Some(&group), None, true,
        ).await;
        return match result {
            Ok(Some((AttemptMutationResult::Receipt(phase), trace))) if phase == "completion_unknown" => {
                Ok(json!({"state":"selector_pending","reads":trace.record_reads,"writes":trace.records_written,
                    "readBytes":trace.payload_read,"writtenBytes":trace.payload_written}))
            }
            Ok(Some((AttemptMutationResult::Receipt(phase), trace))) if phase == "relay_accepted" => {
                // A concurrent retry can have settled the receipt already.
                // Normal completion clears the proof in its protocol commit.
                let current = load(sql)?.ok_or_else(corrupt)?;
                if current.revision == row.revision {
                    let scope = open_scope(sql, key, project, row)?;
                    scope.commit_protocol_change(None, None, None,
                        Some(ProtocolWrite::Live(LiveWrite(LiveChange::FinishRecoveryProof(live, owner)))))?;
                }
                Ok(json!({"state":"advanced","reads":trace.record_reads,"writes":trace.records_written,
                    "readBytes":trace.payload_read,"writtenBytes":trace.payload_written}))
            }
            Err(error) if recovery_refused(&error) => Ok(json!({"state":"resource_refused","skip":tag})),
            Err(error) => Err(error),
            _ => Err("retained receipt did not match its journal operation".into()),
        };
    }
    if matches!(action, Action::Image | Action::RestoreImage) {
        let restoring = action == Action::RestoreImage;
        let fail_install = qualification.and_then(|input| input["qualificationImageFailure"].as_bool()) == Some(true);
        let result = if restoring {
            partitioned::advance_restore(scope, live, group, fail_install).await
        } else {
            partitioned::advance(scope, live, group)
        };
        return result.or_else(|error| {
            if matches!(error.as_str(), ELECTIVE_CAPACITY | partitioned::RESTORE_CONFLICT) {
                // The failed page rolled back. Existing staging can drain
                // without claiming further admission capacity.
                partitioned::abandon(open_scope(sql, key, project, row)?, tag, restoring)
            } else if fail_install && error == "crash_injected:before_head" {
                Ok(json!({"state":"image_commit_rolled_back"}))
            } else if recovery_refused(&error) {
                Ok(json!({"state":"resource_refused","skip":tag}))
            } else {
                Err(error)
            }
        });
    }
    if action == Action::CollectImage {
        return partitioned::collect(scope, live, group);
    }
    if action == Action::Custody {
        return recover_custody(scope, live, &group, &tag, metadata.removed_copies.contains(&tag),
            qualification.is_some_and(|input| input["qualificationOutputIds"] == true)).await;
    }
    if matches!(action, Action::Supersession | Action::Drain) {
        let change = if action == Action::Drain {
            live.messages.validate(metadata.groups.into_iter(), u64::try_from(row.revision).map_err(|_| corrupt())?)?;
            LiveChange::Drain(live, group)
        }
            else { LiveChange::Supersession(live, group) };
        return match scope.commit_protocol_change(None, None, None,
            Some(ProtocolWrite::Live(LiveWrite(change)))) {
            Ok(trace) => Ok(json!({"state":"advanced","terminalDrain":action == Action::Drain,"reads":trace.record_reads,"writes":trace.records_written,
                "readBytes":trace.payload_read,"writtenBytes":trace.payload_written})),
            Err(error) if recovery_refused(&error) => Ok(json!({"state":"resource_refused","skip":tag})),
            Err(error) => Err(error),
        };
    }
    if action == Action::Repair {
        let (session, mut directories) = open_with_images(&mut scope, &group, ImageSelection::Committed(live), Vec::new())?;
        let reader = directories.reader()?;
        let view = directories.live.as_mut().ok_or_else(corrupt)?;
        let work = SelectorWork::Repair(view.root.repairs.get(&tag).ok_or_else(corrupt)?.revision());
        view.resume_recovery_proof(&mut scope.store, &tag, &work)?;
        let result = reader.run(&session, async {
            let view = directories.live.as_mut().ok_or_else(corrupt)?;
            let pass = view.root.repairs.remove(&tag).ok_or_else(corrupt)?;
            if let Some(next) = pass.advance(&session, &group)? {
                view.root.repairs.insert(tag.clone(), next);
            }
            view.repair_dirty = true;
            if reader.pending_selectors()?.is_some() {
                return Err("refused repair awaits selector proof".into());
            }
            scope.commit_protocol_change(Some(&session), None, None, Some(ProtocolWrite::Update(directories)))
        }).await;
        if reader.pending_selectors()?.is_some() {
            let scope = open_scope(sql, key, project, row)?;
            return persist_selector_progress(scope, &reader, &tag, work)?.ok_or_else(corrupt);
        }
        return match result {
            Ok(trace) => Ok(json!({"state":"advanced","repair":true,"reads":trace.record_reads,"writes":trace.records_written,
                "releasedInput":trace.writes_by_family.contains_key(custody::FAMILY),
                "readBytes":trace.payload_read,"writtenBytes":trace.payload_written})),
            Err(error) if recovery_refused(&error) => Ok(json!({"state":"resource_refused","skip":tag})),
            Err(error) => Err(error),
        };
    }
    let output = action == Action::Output;
    let images = if output { ImageSelection::Committed(live) } else { ImageSelection::ReplayAnchors(live) };
    let (session, mut directories) = open_with_images(&mut scope, &group, images, Vec::new())?;
    let reader = directories.reader()?;
    let qualify_output = qualification.is_some_and(|input| input["qualificationOutputIds"] == true);
    let qualify_rollback = output && qualify_output && qualification
        .and_then(|input| input["qualificationOutputFailure"].as_str()) == Some(tag.as_str());
    let qualify_convergence_rollback = !output && qualify_output && qualification
        .is_some_and(|input| input["qualificationConvergenceFailure"] == true);
    let probe_limit = (qualify_output && qualification
        .is_some_and(|input| input["qualificationSingleReplayProbe"] == true)).then_some(1);
    let work = if output {
        None
    } else {
        let view = directories.live.as_mut().ok_or_else(corrupt)?;
        let work = SelectorWork::Replay(view.root.replay.get(&tag).ok_or_else(corrupt)?.revision);
        view.resume_recovery_proof(&mut scope.store, &tag, &work)?;
        Some(work)
    };
    // A cold isolate starts the native search again from the exact frozen
    // pass. Warm slices can reuse speculative search after the native source
    // check. Publish scratch progress only after the scoped commit succeeds.
    let mut native_replay = (!output).then(|| sql.native_replays.borrow_mut().remove(&tag)).flatten();
    let action = reader.run(&session, async {
        let mut output_ids = Vec::new();
        let mut convergence_pending = false;
        let mut native_probes = None;
        let source_epoch = (!output && qualify_output)
            .then(|| session.epoch(&group)).transpose().map_err(|error| error.to_string())?;
        let (settled, chats) = if output {
            session.settle_pending_output(&group, |events| {
                if qualify_output {
                    output_ids.extend(events.iter().filter_map(|event| match event {
                        cgka_traits::GroupEvent::MessageReceived {message_id, ..} => Some(hex::encode(message_id.as_slice())),
                        _ => None,
                    }));
                }
            }).map_err(|error| error.to_string())?
        } else {
            if qualify_output {
                if let Some(epoch) = qualification.and_then(|input| input["qualificationSelectorEpoch"].as_u64()) {
                    qualification::require_empty_selector(&session, &group, cgka_traits::EpochId(epoch))?;
                }
            }
            (convergence_pending, native_probes) = advance_replay(
                &session, &group, &mut directories, row.revision, Some(&mut native_replay), probe_limit,
            ).await?;
            (0, 0)
        };
        if reader.pending_selectors()?.is_some() {
            return Err("buffered recovery awaits selector proof".into());
        }
        let epoch = source_epoch.map(|_| session.epoch(&group)).transpose().map_err(|error| error.to_string())?;
        let changed_epoch = source_epoch != epoch;
        let abort = qualify_rollback || qualify_convergence_rollback && changed_epoch;
        let trace = scope.commit_protocol_change(
            Some(&session), None, abort.then_some("before_head"), Some(ProtocolWrite::Update(directories)),
        )?;
        Ok::<_, String>((settled, chats, trace, output_ids, convergence_pending, native_probes, source_epoch.zip(epoch)))
    }).await;
    if reader.pending_selectors()?.is_some() {
        let scope = open_scope(sql, key, project, row)?;
        return persist_selector_progress(scope, &reader, &tag, work.ok_or_else(corrupt)?)?.ok_or_else(corrupt);
    }
    match action {
        Ok((settled, chats, trace, output_ids, convergence_pending, native_probes, epochs)) => {
            if let Some(replay) = native_replay {
                let mut cache = sql.native_replays.borrow_mut();
                // Detached groups may leave scratch behind. Bound it to the
                // existing group allowance even if none of them runs again.
                if cache.len() >= MAX_GROUPS {
                    cache.clear();
                }
                cache.insert(tag.clone(), replay);
            }
            let mut result = json!({
            "state":"advanced", "batches":usize::from(!output), "settled":settled, "chats":chats,
            "reads":trace.record_reads,"writes":trace.records_written,
            "readBytes":trace.payload_read,"writtenBytes":trace.payload_written,
            "outputPages":usize::from(output),
            "outputReadBytes":trace.read_bytes_by_family.get(output::FAMILY).copied().unwrap_or(0),
            "outputWrittenBytes":trace.write_bytes_by_family.get(output::FAMILY).copied().unwrap_or(0)
            });
            if convergence_pending {
                result["state"] = json!("convergence_pending");
                result["skip"] = json!(tag);
            }
            // A probe count comes from a committed native yield, not selector progress.
            if let Some(probes) = native_probes {
                result["nativeYieldProbes"] = json!(probes);
            }
            if qualify_output {
                if let Some(probes) = native_probes {
                    result["qualificationNativeReplayProbes"] = json!(probes);
                    result["qualificationNativeReplayEpochs"] = json!(epochs);
                    result["qualificationNativeReplayGroup"] = json!(tag);
                }
                if epochs.is_some_and(|(source, epoch)| source != epoch) {
                    result["qualificationConvergenceApplied"] = json!(epochs);
                }
            }
            if qualify_output && output { result["qualificationOutputIds"] = json!({"group":tag,"ids":output_ids}); }
            Ok(result)
        }
        // Treat refusal as no ownership transfer. Skip this group for this
        // lease cycle so an independent group can still complete work.
        Err(error) if recovery_refused(&error)
            || ((qualify_rollback || qualify_convergence_rollback) && error == "crash_injected:before_head") => Ok(json!({
            "state":if output {"output_blocked"} else {"resource_refused"},
            "skip":tag, "qualificationOutputRolledBack":qualify_rollback && error == "crash_injected:before_head",
            "qualificationConvergenceRolledBack":qualify_convergence_rollback && error == "crash_injected:before_head",
            "qualificationRefusal":qualify_output.then_some(error)
        })),
        Err(error) => Err(error),
    }
}

pub(in crate::durable) async fn rejoin(
    sql: &AccountSql, key: [u8; 32], project: &str, row: &Row, command: &Command,
) -> Result<Value> {
    let mut scope = open_scope(sql, key, project, row)?;
    sync_metadata(&mut scope, command)?;
    let tag = command.group_id_hex.as_ref().or(command.group_id_hex_camel.as_ref())
        .ok_or("groupIdHex is required")?;
    let group = parse_group_hex(tag)?;
    let tag = hex::encode(group.as_slice());
    let live = live::Root::open(&mut scope)?;
    let confirming = command.op == "confirm_rejoin";
    if confirming && (live.messages.cutovers().any(|(_, group)| group == tag)
        || live.repairs.contains_key(&tag)
        || live.replay.get(&tag).is_some_and(|pass| !pass.parked)
        || live.has_pending_output(&group, u64::try_from(row.revision).map_err(|_| corrupt())?)?
        || scope.has_unsettled_group_publication(&tag)?)
    {
        return Err("group epoch is unsettled".into());
    }
    let images = if confirming { ImageSelection::WelcomeTarget(live) } else { ImageSelection::Committed(live) };
    let (session, directories) = open_with_images(&mut scope, &group, images, Vec::new())?;
    let reader = directories.reader()?;
    let input = command.message.as_ref();
    let selector_scope = json!({"group":tag,"target":tag,
        "event":input.and_then(|input| input.get("welcomeId")),"revision":row.revision});
    resume_scoped_selectors(&reader, command, &selector_scope)?;
    let result = reader.run(&session, async {
        if !confirming {
            let offers = session.pending_rejoins(&group).map_err(|error| error.to_string())?;
            return Ok(json!({"offers":offers}));
        }
        let input = input.ok_or("rejoin consent is required")?;
        let decode = |field: &str| input[field].as_str().filter(|value| value.len() == 64)
            .and_then(|value| hex::decode(value).ok()).ok_or("invalid rejoin consent");
        let welcome = cgka_traits::MessageId::new(decode("welcomeId")?);
        let token = decode("localStateToken")?;
        session.confirm_rejoin(&group, &welcome, &token).await.map_err(|error| error.to_string())?;
        let epoch = session.epoch(&group).map_err(|error| error.to_string())?;
        if reader.pending_selectors()?.is_some() {
            return Err("rejoin awaits selector proof".into());
        }
        scope.commit_protocol_change(Some(&session), None, command.fault.as_deref(), Some(ProtocolWrite::Update(directories)))?;
        Ok(json!({"groupIdHex":tag,"installedEpoch":epoch,"confirmed":true}))
    }).await;
    if let Some(pending) = scoped_selector_pending(&reader, selector_scope)? {
        return Ok(pending);
    }
    result
}

fn candidates(
    pages: &[std::result::Result<Vec<Value>, String>], plan: &SyncPlan,
    filter: &marmot_worker_runtime::RelayFilter, suffix: Option<&BTreeSet<String>>,
) -> Result<impl Iterator<Item = Value>> {
    let route = plan.scoped_route.as_deref().map(hex::decode).transpose().map_err(|_| corrupt())?;
    let account = hex::decode(&plan.account).map_err(|_| corrupt())?;
    let mut verified = BTreeMap::new();
    if route.is_some() || plan.stream == "inbox-1059" {
        for event in pages.iter().filter_map(|page| page.as_ref().ok()).flatten() {
            if suffix.is_some_and(|ids| !event["id"].as_str().is_some_and(|id| ids.contains(id))) {
                continue;
            }
            if let Some(input) = Session::verify_relay_event(event.clone(), filter) {
                if route.as_ref().map_or_else(|| input.is_account_transport_for(&account), |route| input.is_group_transport_for(route)) {
                    verified.entry(input.position).or_insert_with(|| event.clone());
                }
            }
        }
    }
    Ok(verified.into_values())
}

async fn capture_inbox(
    mut scope: ScopedAccount<'_>, live: live::Root, plan: &SyncPlan,
    pages: &[std::result::Result<Vec<Value>, String>], filter: &marmot_worker_runtime::RelayFilter,
) -> Result<Value> {
    let state = scope.store.retained_sync_state(scope.row, &scope.head)?;
    if !sync_window_matches(&state.binding, &state.cursors, &scope.row.account_hex, plan) {
        return Ok(json!({"stream":plan.stream,"failed":true,"hold":"stale_page","ingested":0}));
    }
    let window = verify_sync_page(pages, filter);
    let newest = window.verified.last_key_value().map(|((stamp, _), _)| *stamp);
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    let mut unseen = Vec::new();
    for event in candidates(pages, plan, filter, None)? {
        let id = hex::decode(event["id"].as_str().ok_or_else(corrupt)?).map_err(|_| corrupt())?;
        if !live.messages.owns_inbox_transport(&mut scope.store, revision, &cgka_traits::MessageId::new(id))? {
            unseen.push(event);
        }
    }
    let mut queue = live.custody.open(&mut scope.store, ACCOUNT)?;
    let (accepted, refused) = queue.accept(unseen)?;
    let account_view = cgka_traits::GroupId::new(Vec::new());
    let (session, mut directories) = open_with_images(&mut scope, &account_view, ImageSelection::Committed(live), Vec::new())?;
    let reader = directories.reader()?;
    let result = reader.run(&session, async {
        let hold = if refused != 0 { Some("custody_capacity") } else { window.hold };
        let mut result = commit_sync_window(&session, plan, hold, window.until, newest, Vec::new())?;
        if accepted != 0 {
            directories.live.as_mut().ok_or_else(corrupt)?.custody_edit = Some(queue);
        }
        let trace = scope.commit_protocol_change(Some(&session), None, None, Some(ProtocolWrite::Update(directories)))?;
        result["custodyAccepted"] = json!(accepted);
        result["custodyRefused"] = json!(refused);
        result["custodyTrace"] = json!(trace);
        Ok(result)
    }).await;
    match result {
        Err(error) if recovery_refused(&error) => Ok(json!({"stream":plan.stream,"failed":true,
            "hold":"custody_capacity","custodyAccepted":0,"custodyRefused":accepted+refused,"ingested":0})),
        result => result,
    }
}

async fn recover_inbox(
    sql: &AccountSql, key: [u8; 32], project: &str, row: &Row, initial: ScopedAccount<'_>, root: live::Root,
) -> Result<Value> {
    const WAITING: &str = "canonical inbox has not taken custody";
    let mut view = Some((initial, root));
    let mut target = None;
    loop {
        let (mut scope, live) = if let Some(view) = view.take() { view } else {
            let mut scope = open_scope(sql, key, project, row)?;
            let live = live::Root::open(&mut scope)?;
            (scope, live)
        };
        let mut queue = live.custody.open(&mut scope.store, ACCOUNT)?;
        let event = Session::verify_relay_event(queue.first()?, &marmot_worker_runtime::RelayFilter::new())
            .ok_or_else(corrupt)?;
        let empty = cgka_traits::GroupId::new(Vec::new());
        let group = target.as_ref().unwrap_or(&empty);
        let images = if target.is_some() {
            let tag = hex::encode(group.as_slice());
            if live.messages.is_detached(group)
                || live.messages.cutovers().any(|(_, group)| group == tag)
                || live.repairs.contains_key(&tag)
                || live.replay.get(&tag).is_some_and(|pass| !pass.parked)
                || live.has_pending_output(group, u64::try_from(row.revision).map_err(|_| corrupt())?)?
                || scope.has_unsettled_group_publication(&tag)?
            {
                return Ok(json!({"state":"custody_blocked","skip":ACCOUNT}));
            }
            ImageSelection::WelcomeTarget(live)
        } else { ImageSelection::Committed(live) };
        let opened = open_with_images(&mut scope, group, images, Vec::new());
        let (session, mut directories) = match opened {
            Err(error) if recovery_refused(&error) => return Ok(json!({"state":"custody_blocked","skip":ACCOUNT})),
            opened => opened?,
        };
        let reader = directories.reader()?;
        let work = SelectorWork::Inbox {target:hex::encode(group.as_slice()), event:event.position.1.clone()};
        directories.live.as_mut().ok_or_else(corrupt)?.resume_recovery_proof(&mut scope.store, ACCOUNT, &work)?;
        let attempt = reader.run(&session, async {
            if session.ingest_scoped_account_event(event).await.map_err(|error| error.to_string())?.needs_relay_retry
                || reader.pending_selectors()?.is_some()
            {
                return Err(WAITING.into());
            }
            queue.remove_first();
            directories.live.as_mut().ok_or_else(corrupt)?.custody_edit = Some(queue);
            scope.commit_protocol_change(Some(&session), None, None, Some(ProtocolWrite::Update(directories)))
        }).await;
        if reader.pending_selectors()?.is_some() {
            let scope = open_scope(sql, key, project, row)?;
            return persist_selector_progress(scope, &reader, ACCOUNT, work)?.ok_or_else(corrupt);
        }
        if target.is_none() {
            if let Some(discovered) = session.storage().requested_welcome_target().map_err(|error| error.to_string())? {
                // The pinned join rolled back both the KeyPackage and the
                // provisional unverified target. Retry the same signed input.
                target = Some(discovered);
                continue;
            }
        }
        return match attempt {
            Ok(trace) => Ok(json!({"state":"advanced","custody":1,
                "reads":trace.record_reads,"writes":trace.records_written,
                "readBytes":trace.payload_read,"writtenBytes":trace.payload_written})),
            Err(error) if error == WAITING || recovery_refused(&error) => {
                Ok(json!({"state":"custody_blocked","skip":ACCOUNT}))
            }
            Err(error) => Err(error),
        };
    }
}

fn capture_page(
    mut scope: ScopedAccount<'_>, live: live::Root, tag: &str, plan: &SyncPlan,
    pages: &[std::result::Result<Vec<Value>, String>], filter: &marmot_worker_runtime::RelayFilter,
) -> Result<Value> {
    let mut queue = live.custody.open(&mut scope.store, tag)?;
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    let events = unprocessed_group_events(&live, &mut scope.store, revision, tag, candidates(pages, plan, filter, None)?)?;
    let (mut accepted, mut refused) = queue.accept(events)?;
    let mut trace = Value::Null;
    let mut pending = live.custody.contains(tag);
    if accepted != 0 {
        match scope.commit_protocol_change(None, None, None, Some(ProtocolWrite::Live(LiveWrite(LiveChange::Custody(live, queue))))) {
            Ok(committed) => {
                trace = json!(committed);
                pending = true;
            }
            Err(error) if recovery_refused(&error) => {
                refused += accepted;
                accepted = 0;
            }
            Err(error) => return Err(error),
        }
    }
    let hold = if refused != 0 { "custody_capacity" } else if pending { "custody_pending" } else { "unowned_ingress" };
    Ok(json!({"stream":plan.stream,"failed":true,"hold":hold,"ingested":0,
        "custodyAccepted":accepted,"custodyRefused":refused,"custodyTrace":trace}))
}

fn unprocessed_group_events(
    live: &live::Root, store: &mut Store<'_>, revision: u64, tag: &str, events: impl Iterator<Item = Value>,
) -> Result<Vec<Value>> {
    let mut unprocessed = Vec::new();
    for event in events {
        let id = hex::decode(event["id"].as_str().ok_or_else(corrupt)?).map_err(|_| corrupt())?;
        match live.messages.processed_transport_owner(store, revision, &cgka_traits::MessageId::new(id))? {
            None => unprocessed.push(event),
            Some(owner) if hex::encode(owner.as_slice()) == tag => (),
            Some(_) => return Err(corrupt()),
        }
    }
    Ok(unprocessed)
}

async fn recover_custody(
    mut scope: ScopedAccount<'_>, live: live::Root, group: &cgka_traits::GroupId, tag: &str,
    removed: bool, qualification: bool,
) -> Result<Value> {
    const WAITING: &str = "canonical ingress has not taken custody";
    let blocked = |reason: &str| {
        let mut response = json!({"state":"custody_blocked","skip":tag});
        if qualification { response["qualificationCustodyReason"] = json!(reason); }
        response
    };
    let mut queue = live.custody.open(&mut scope.store, tag)?;
    let Some((index, event)) = queue.first_runnable(removed) else {
        // A legacy queue pointer may predate the released-only projection.
        return Ok(blocked("no runnable custody entry"));
    };
    let event = Session::verify_relay_event(event, &marmot_worker_runtime::RelayFilter::new())
        .ok_or_else(corrupt)?;
    let work = SelectorWork::Custody(event.position.1.clone());
    let (sql, key, project, row) = (scope.store.sql, scope.key, scope.project, scope.row);
    let opened = open_with_images(&mut scope, group, ImageSelection::ReplayAnchors(live), Vec::new());
    let (session, mut directories) = match opened {
        Err(error) if recovery_refused(&error) => return Ok(blocked(&error)),
        opened => opened?,
    };
    let reader = directories.reader()?;
    directories.live.as_mut().ok_or_else(corrupt)?.resume_recovery_proof(&mut scope.store, tag, &work)?;
    let attempt = reader.run(&session, async {
        let ordinal = queue.original_arrival(&event.position.1);
        let ingress = session.ingest_owned_relay_event(group, event, ordinal).await.map_err(|error| error.to_string())?;
        if ingress.needs_relay_retry || reader.pending_selectors()?.is_some() {
            return Err(WAITING.into());
        }
        queue.remove(index);
        directories.live.as_mut().ok_or_else(corrupt)?.custody_edit = Some(queue);
        scope.commit_protocol_change(Some(&session), None, None, Some(ProtocolWrite::Update(directories)))
    }).await;
    if reader.pending_selectors()?.is_some() {
        let scope = open_scope(sql, key, project, row)?;
        return persist_selector_progress(scope, &reader, tag, work)?.ok_or_else(corrupt);
    }
    match attempt {
        Ok(trace) => Ok(json!({"state":"advanced","custody":1,
            "reads":trace.record_reads,"writes":trace.records_written,
            "readBytes":trace.payload_read,"writtenBytes":trace.payload_written})),
        Err(error) if error == WAITING || recovery_refused(&error) => Ok(blocked(&error)),
        Err(error) => Err(error),
    }
}

fn resume_scoped_selectors(reader: &super::super::live_messages::Reader, command: &Command, identity: &Value) -> Result<()> {
    let hint = command.message.as_ref().and_then(|input| input.get("selector"));
    let token = hint.filter(|hint| ["group", "target", "event", "revision"].iter().all(|key| hint[*key] == identity[*key]))
        .and_then(|hint| hint["proof"].as_str());
    reader.resume_selectors(token)
}

fn scoped_selector_pending(reader: &super::super::live_messages::Reader, mut identity: Value) -> Result<Option<Value>> {
    Ok(reader.pending_selectors()?.map(|proof| {
        identity["proof"] = proof["selectorContinuation"].clone();
        json!({"state":"selector_pending","selector":identity,"reads":proof["selectorTrace"]["recordReads"],
            "readBytes":proof["selectorTrace"]["payloadRead"]})
    }))
}

fn recovery_exclusions(command: &Command) -> Result<BTreeSet<String>> {
    let Some(values) = command.message.as_ref().and_then(|input| input["skip"].as_array()) else {
        return Ok(BTreeSet::new());
    };
    if values.len() > MAX_GROUPS + 1 {
        return Err("too many recovery exclusions".into());
    }
    values.iter().map(|value| {
        let tag = value.as_str().ok_or("recovery group is invalid")?;
        if tag != ACCOUNT { parse_group_hex(tag)?; }
        Ok(tag.to_owned())
    }).collect()
}

fn recovery_refused(error: &str) -> bool {
    matches!(error, ELECTIVE_CAPACITY | KEY_PACKAGE_SLOT_CAPACITY | "storage capacity exhausted"
        | "storage: storage capacity exhausted" | "granular protocol capacity exhausted"
        | "retained image rehearsal envelope exceeded" | "group cleanup owns this installation")
        || error.contains("exceeds its envelope")
        || error.contains("exceeds its transaction envelope")
        || error.contains("complete MDK selector exceeds its operation envelope")
        || error.contains("selector retry exceeds its query envelope")
        || error.contains("message operation exceeded its sealed proof allowance")
}

pub(super) fn open_scope<'a>(
    sql: &'a AccountSql, key: [u8; 32], project: &'a str, row: &'a Row,
) -> Result<ScopedAccount<'a>> {
    let mut store = Store::new(sql, &key, project, row)?;
    let head = store.retained_rehearsal_head(row)?;
    Ok(ScopedAccount { store, row, key, project, head, read_only_publication: None })
}

pub(in crate::durable) fn retained_sync_metadata(
    sql: &AccountSql, key: [u8; 32], project: &str, row: &Row, command: &Command,
) -> Result<(RetainedSyncState, bool)> {
    let mut scope = open_scope(sql, key, project, row)?;
    let state = sync_metadata(&mut scope, command)?;
    let live = live::Root::open(&mut scope)?;
    let runnable = live.recovery_work(&BTreeSet::new(), &state.removed_copies).is_some();
    Ok((state, runnable))
}

pub(in crate::durable::granular::scoped) fn sync_metadata(
    scope: &mut ScopedAccount<'_>, command: &Command,
) -> Result<RetainedSyncState> {
    let state = scope.store.retained_sync_state(scope.row, &scope.head)?;
    if command.sender_pubkey.as_ref().is_some_and(|sender| sender != &scope.row.account_hex) {
        return Err("sender identity mismatch".into());
    }
    if command.recipient.as_ref().is_some_and(|recipient| recipient != &state.binding.recipient_hex) {
        return Err("recipient identity mismatch".into());
    }
    Ok(state)
}

pub(in crate::durable) async fn ingest_sync(
    sql: &AccountSql, key: [u8; 32], project: &str, row: &Row, plan: &SyncPlan,
    pages: Vec<std::result::Result<Vec<Value>, String>>,
    filter: &marmot_worker_runtime::RelayFilter,
    fail_after_ingress: bool,
) -> Result<Value> {
    if plan.stream == "inbox-1059" {
        let mut scope = open_scope(sql, key, project, row)?;
        let live = live::Root::open(&mut scope)?;
        return capture_inbox(scope, live, plan, &pages, filter).await;
    }
    let group = parse_group_hex(plan.scoped_group.as_deref().ok_or("scoped sync group is unavailable")?)?;
    let tag = hex::encode(group.as_slice());
    let mut anchors = false;
    loop {
        let mut scope = open_scope(sql, key, project, row)?;
        let state = scope.store.retained_sync_state(row, &scope.head)?;
        let installation = state.joined.iter().find(|route| route.group == tag);
        if !state.groups.contains(&group) || plan.joined.as_ref() != installation
            || !sync_window_matches(&state.binding, &state.cursors, &row.account_hex, plan)
        {
            return Ok(json!({"stream":plan.stream,"failed":true,"hold":"stale_page","ingested":0}));
        }
        let live = live::Root::open(&mut scope)?;
        if live.custody.contains(&tag) || live.repairs.contains_key(&tag)
            || live.replay.get(&tag).is_some_and(|pass| !pass.parked)
            || live.has_pending_output(&group, u64::try_from(row.revision).map_err(|_| corrupt())?)?
        {
            return capture_page(scope, live, &tag, plan, &pages, filter);
        }
        let convergence_parked = live.replay.get(&tag).is_some_and(|pass| pass.parked);
        let images = if anchors { ImageSelection::ReplayAnchors(live) } else { ImageSelection::Committed(live) };
        let (session, mut directories) = open_with_images(&mut scope, &group, images, Vec::new())?;
        let reader = directories.reader()?;
        let attempt = reader.run(&session, async {
            if !sync_matches(&session, plan)? {
                return Ok(json!({"stream":plan.stream,"failed":true,"hold":"stale_page","ingested":0}));
            }
            let mut deferred = BTreeSet::new();
            let mut result = apply_sync_page(&session, &pages, plan, filter, fail_after_ingress, Some((&group, convergence_parked)),
                plan.scoped_route.as_ref().map(|_| &mut deferred)).await?;
            if reader.pending_selectors()?.is_some() {
                return Err("sync page awaits selector proof".into());
            }
            if !deferred.is_empty() {
                let live = directories.live.as_mut().ok_or_else(corrupt)?;
                let mut queue = live.root.custody.open(&mut scope.store, &tag)?;
                let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
                let events = unprocessed_group_events(&live.root, &mut scope.store, revision, &tag,
                    candidates(&pages, plan, filter, Some(&deferred))?)?;
                let (accepted, refused) = queue.accept(events)?;
                result["custodyAccepted"] = json!(accepted);
                result["custodyRefused"] = json!(refused);
                if accepted != 0 {
                    live.custody_edit = Some(queue);
                    result["hold"] = json!(if refused == 0 {"custody_pending"} else {"custody_capacity"});
                }
            }
            scope.commit_protocol_change(
                Some(&session), None, None, Some(ProtocolWrite::Update(directories)),
            )?;
            Ok(result)
        }).await;
        if reader.pending_selectors()?.is_some() {
            // The page transaction has made no progress. Save the verified
            // prefix in custody so recovery can resume proof for an exact ID.
            let mut scope = open_scope(sql, key, project, row)?;
            let live = live::Root::open(&mut scope)?;
            return capture_page(scope, live, &tag, plan, &pages, filter);
        }
        if attempt.is_ok() || anchors || !session.storage().needs_retained_image().map_err(|error| error.to_string())? {
            return attempt;
        }
        // The provider refused to commit the partial page. Retry that same
        // authenticated window once, with the selected group's peel anchors.
        anchors = true;
    }
}

/// A direct submission transfers the same signed envelope into the same
/// queue as relay sync. It never advances a relay discovery cursor.
pub(in crate::durable) fn ingest_direct(
    sql: &AccountSql, key: [u8; 32], project: &str, row: &Row, command: &Command,
) -> Result<Value> {
    let message = decode_message(command.message.clone())?;
    let event = Session::transport_json(&message).map_err(|error| error.to_string())?;
    let verified = Session::verify_relay_event(event.clone(), &marmot_worker_runtime::RelayFilter::new())
        .ok_or("invalid signed transport event")?;
    if verified.position.1 != Session::message_id_hex(&message) {
        return Err("transport identity does not match signed event".into());
    }
    let mut scope = open_scope(sql, key, project, row)?;
    let state = sync_metadata(&mut scope, command)?;
    let binding = state.binding;
    let live = live::Root::open(&mut scope)?;
    let revision = u64::try_from(row.revision).map_err(|_| corrupt())?;
    let owner = if verified.is_account_transport_for(&hex::decode(&row.account_hex).map_err(|_| corrupt())?) {
        if live.messages.owns_inbox_transport(&mut scope.store, revision, &message.id)? {
            return Ok(json!({"chats":[],"custody":"canonical"}));
        }
        ACCOUNT.to_owned()
    } else {
        let routes = binding.nostr_group_hex.zip(binding.group_id_hex).into_iter().chain(binding.migrations.into_values()
            .filter(|migration| migration.pending()).map(|migration| (migration.target_route,migration.target_group)))
            .chain(state.joined.into_iter().map(|route| (route.route, route.group)));
        let group = routes.into_iter().find_map(|(route, group)| {
            let id = parse_group_hex(&group).ok()?;
            if !state.groups.contains(&id) || !verified.is_group_transport_for(&hex::decode(route).ok()?) {
                return None;
            }
            Some(group)
        });
        if let Some(owner) = live.messages.processed_transport_owner(&mut scope.store, revision, &message.id)? {
            if !state.groups.contains(&owner) || group.as_ref().is_some_and(|group| hex::encode(owner.as_slice()) != *group) {
                return Err(corrupt());
            }
            return Ok(json!({"chats":[],"custody":"canonical"}));
        }
        let Some(group) = group else {
            // A relocated route no longer admits fresh work. The exact
            // signed envelope may already have a durable native raw owner.
            if live.messages.raw_transport_owner(&mut scope.store, revision, &message)?
                .is_some_and(|owner| state.groups.contains(&owner))
            {
                return Ok(json!({"chats":[],"custody":"canonical"}));
            }
            for group in &state.groups {
                let owner = hex::encode(group.as_slice());
                if live.custody.contains(&owner) && live.custody.open(&mut scope.store, &owner)?.owns_signed_event(&event) {
                    return Ok(json!({"chats":[],"custody":"retained"}));
                }
            }
            return Err("transport is outside the configured conversation".into());
        };
        group
    };
    let mut queue = live.custody.open(&mut scope.store, &owner)?;
    let (accepted, refused) = queue.accept([event])?;
    if refused != 0 { return Err(ELECTIVE_CAPACITY.into()); }
    if accepted != 0 {
        scope.commit_protocol_change(None, None, command.fault.as_deref(), Some(ProtocolWrite::Live(LiveWrite(LiveChange::Custody(live, queue)))))?;
    }
    Ok(json!({"chats":[],"custody":"retained"}))
}
