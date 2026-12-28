//! Scheduler-driven work for the inactive scoped provider. The caller takes
//! the existing D1 sync lease. A DO request claims only its current SQLite
//! authority and commits one output or replay action.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action { Output, Replay, Custody }

pub(in crate::durable) async fn recover(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    row: &Row,
    command: &Command,
) -> Result<Value> {
    let mut scope = open_scope(sql, key, project, row)?;
    let live = live::Root::open(&mut scope)?;
    let excluded = recovery_exclusions(command)?;
    let binding = sync_metadata(&mut scope, command)?.0;
    if binding.project_id != project {
        return Err("project identity mismatch".into());
    }
    let parked = live.replay.values().filter(|pass| pass.parked).count();
    let Some((tag, action)) = live.recovery_work(&excluded) else {
        return Ok(json!({"state":if parked == 0 {"idle"} else {"parked"}}));
    };
    let group = parse_group_hex(tag)?;
    let tag = tag.to_owned();
    if action == Action::Custody {
        return recover_custody(scope, live, &group, &tag).await;
    }
    let output = action == Action::Output;
    let images = if output { ImageSelection::Committed(live) } else { ImageSelection::ReplayAnchors(live) };
    let (session, mut directories) = open_with_images(&mut scope, &group, images, Vec::new())?;
    let reader = directories.reader()?;
    let hint = command.message.as_ref().and_then(|input| input.get("selector"));
    let token = hint.filter(|hint| hint["group"] == tag && hint["revision"].as_i64() == Some(row.revision))
        .and_then(|hint| hint["proof"].as_str());
    reader.resume_selectors(token)?;
    let action = reader.run(&session, async {
        let (settled, chats) = if output {
            session.settle_pending_output(&group).map_err(|error| error.to_string())?
        } else {
            advance_replay(&session, &group, &mut directories, row.revision).await?;
            (0, 0)
        };
        if reader.pending_selectors()?.is_some() {
            return Err("buffered recovery awaits selector proof".into());
        }
        let trace = scope.commit_protocol_change(
            Some(&session), None, None, Some(ProtocolWrite::Update(directories)),
        )?;
        Ok::<_, String>((settled, chats, trace))
    }).await;
    if let Some(proof) = reader.pending_selectors()? {
        return Ok(json!({
            "state":"selector_pending",
            "selector":{"group":tag,"revision":row.revision,"proof":proof["selectorContinuation"]},
            "reads":proof["selectorTrace"]["recordReads"],
            "readBytes":proof["selectorTrace"]["payloadRead"]
        }));
    }
    match action {
        Ok((settled, chats, trace)) => Ok(json!({
            "state":"advanced", "batches":usize::from(!output), "settled":settled, "chats":chats,
            "reads":trace.record_reads,"writes":trace.records_written,
            "readBytes":trace.payload_read,"writtenBytes":trace.payload_written,
            "outputPages":usize::from(output),
            "outputReadBytes":trace.read_bytes_by_family.get(output::FAMILY).copied().unwrap_or(0),
            "outputWrittenBytes":trace.write_bytes_by_family.get(output::FAMILY).copied().unwrap_or(0)
        })),
        // Treat refusal as no ownership transfer. Skip this group for this
        // lease cycle so an independent group can still complete work.
        Err(error) if recovery_refused(&error) => Ok(json!({
            "state":if output {"output_blocked"} else {"resource_refused"},
            "skip":tag
        })),
        Err(error) => Err(error),
    }
}

fn candidates(
    pages: &[std::result::Result<Vec<Value>, String>], plan: &SyncPlan,
    filter: &marmot_worker_runtime::RelayFilter, suffix: Option<&BTreeSet<String>>,
) -> Result<impl Iterator<Item = Value>> {
    let route = plan.scoped_route.as_deref().map(hex::decode).transpose().map_err(|_| corrupt())?;
    let mut verified = BTreeMap::new();
    if let Some(route) = &route {
        for event in pages.iter().filter_map(|page| page.as_ref().ok()).flatten() {
            if suffix.is_some_and(|ids| !event["id"].as_str().is_some_and(|id| ids.contains(id))) {
                continue;
            }
            if let Some(input) = Session::verify_relay_event(event.clone(), filter) {
                if input.is_group_transport_for(route) {
                    verified.entry(input.position).or_insert_with(|| event.clone());
                }
            }
        }
    }
    Ok(verified.into_values())
}

fn capture_page(
    mut scope: ScopedAccount<'_>, live: live::Root, tag: &str, plan: &SyncPlan,
    pages: &[std::result::Result<Vec<Value>, String>], filter: &marmot_worker_runtime::RelayFilter,
) -> Result<Value> {
    let mut queue = live.custody.open(&mut scope.store, tag)?;
    let (mut accepted, mut refused) = queue.accept(candidates(pages, plan, filter, None)?)?;
    let mut trace = Value::Null;
    let mut pending = live.custody.contains(tag);
    if accepted != 0 {
        match scope.commit_protocol_change(None, None, None, Some(ProtocolWrite::Custody(CustodyWrite(live, queue)))) {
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

async fn recover_custody(
    mut scope: ScopedAccount<'_>, live: live::Root, group: &cgka_traits::GroupId, tag: &str,
) -> Result<Value> {
    const WAITING: &str = "canonical ingress has not taken custody";
    let mut queue = live.custody.open(&mut scope.store, tag)?;
    let event = Session::verify_relay_event(queue.first()?, &marmot_worker_runtime::RelayFilter::new())
        .ok_or_else(corrupt)?;
    let (session, mut directories) = open_with_images(&mut scope, group, ImageSelection::ReplayAnchors(live), Vec::new())?;
    let reader = directories.reader()?;
    let attempt = reader.run(&session, async {
        let ingress = session.ingest_verified_relay_event_in_group(group, event).await.map_err(|error| error.to_string())?;
        if ingress.needs_relay_retry {
            return Err(WAITING.into());
        }
        queue.remove_first();
        directories.live.as_mut().ok_or_else(corrupt)?.custody_edit = Some(queue);
        scope.commit_protocol_change(Some(&session), None, None, Some(ProtocolWrite::Update(directories)))
    }).await;
    match attempt {
        Ok(trace) => Ok(json!({"state":"advanced","custody":1,
            "reads":trace.record_reads,"writes":trace.records_written,
            "readBytes":trace.payload_read,"writtenBytes":trace.payload_written})),
        Err(error) if error == WAITING || recovery_refused(&error) => {
            Ok(json!({"state":"custody_blocked","skip":tag}))
        }
        Err(error) => Err(error),
    }
}

fn recovery_exclusions(command: &Command) -> Result<BTreeSet<String>> {
    let Some(values) = command.message.as_ref().and_then(|input| input["skip"].as_array()) else {
        return Ok(BTreeSet::new());
    };
    if values.len() > MAX_GROUPS {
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
        | "storage: storage capacity exhausted" | "granular protocol capacity exhausted")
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
) -> Result<(marmot_worker_runtime::AccountBinding, Vec<marmot_worker_runtime::SyncCursor>, bool)> {
    let mut scope = open_scope(sql, key, project, row)?;
    let (binding, cursors) = sync_metadata(&mut scope, command)?;
    let live = live::Root::open(&mut scope)?;
    Ok((binding, cursors, live.recovery_work(&BTreeSet::new()).is_some()))
}

fn sync_metadata(
    scope: &mut ScopedAccount<'_>, command: &Command,
) -> Result<(marmot_worker_runtime::AccountBinding, Vec<marmot_worker_runtime::SyncCursor>)> {
    let (binding, cursors) = scope.store.retained_sync_state(scope.row, &scope.head)?;
    if command.sender_pubkey.as_ref().is_some_and(|sender| sender != &scope.row.account_hex) {
        return Err("sender identity mismatch".into());
    }
    if command.recipient.as_ref().is_some_and(|recipient| recipient != &binding.recipient_hex) {
        return Err("recipient identity mismatch".into());
    }
    Ok((binding, cursors))
}

pub(in crate::durable) async fn ingest_sync(
    sql: &AccountSql, key: [u8; 32], project: &str, row: &Row, plan: &SyncPlan,
    pages: Vec<std::result::Result<Vec<Value>, String>>,
    filter: &marmot_worker_runtime::RelayFilter,
    fail_after_ingress: bool,
) -> Result<Value> {
    let group = parse_group_hex(plan.scoped_group.as_deref().ok_or("scoped sync group is unavailable")?)?;
    let tag = hex::encode(group.as_slice());
    let mut anchors = false;
    loop {
        let mut scope = open_scope(sql, key, project, row)?;
        let live = live::Root::open(&mut scope)?;
        if live.custody.contains(&tag) || live.replay.get(&tag).is_some_and(|pass| !pass.parked)
            || live.has_pending_output(&group, u64::try_from(row.revision).map_err(|_| corrupt())?)?
        {
            let (binding, cursors) = scope.store.retained_sync_state(row, &scope.head)?;
            if !sync_window_matches(&binding, &cursors, &row.account_hex, plan) {
                return Ok(json!({"stream":plan.stream,"failed":true,"hold":"stale_page","ingested":0}));
            }
            return capture_page(scope, live, &tag, plan, &pages, filter);
        }
        let images = if anchors { ImageSelection::ReplayAnchors(live) } else { ImageSelection::Committed(live) };
        let (session, mut directories) = open_with_images(&mut scope, &group, images, Vec::new())?;
        let reader = directories.reader()?;
        let attempt = reader.run(&session, async {
            if !sync_matches(&session, plan)? {
                return Ok(json!({"stream":plan.stream,"failed":true,"hold":"stale_page","ingested":0}));
            }
            let mut deferred = BTreeSet::new();
            let mut result = apply_sync_page(&session, &pages, plan, filter, fail_after_ingress, Some(&group),
                plan.scoped_route.as_ref().map(|_| &mut deferred)).await?;
            if !deferred.is_empty() {
                let live = directories.live.as_mut().ok_or_else(corrupt)?;
                let mut queue = live.root.custody.open(&mut scope.store, &tag)?;
                let (accepted, refused) = queue.accept(candidates(&pages, plan, filter, Some(&deferred))?)?;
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
        if attempt.is_ok() || anchors || !session.storage().needs_retained_image().map_err(|error| error.to_string())? {
            return attempt;
        }
        // The provider refused to commit the partial page. Retry that same
        // authenticated window once, with the selected group's peel anchors.
        anchors = true;
    }
}
