//! Scheduler-driven work for the inactive scoped provider. The caller takes
//! the existing D1 sync lease. A DO request claims only its current SQLite
//! authority and commits one output or replay action.
use super::*;
use std::collections::BTreeSet;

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
    let Some((tag, output)) = live.recovery_work(&excluded) else {
        return Ok(json!({"state":if parked == 0 {"idle"} else {"parked"}}));
    };
    let group = parse_group_hex(tag)?;
    let tag = tag.to_owned();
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

fn recovery_exclusions(command: &Command) -> Result<BTreeSet<String>> {
    let Some(values) = command.message.as_ref().and_then(|input| input["skip"].as_array()) else {
        return Ok(BTreeSet::new());
    };
    if values.len() > MAX_GROUPS {
        return Err("too many recovery exclusions".into());
    }
    values.iter().map(|value| {
        let tag = value.as_str().ok_or("recovery group is invalid")?;
        parse_group_hex(tag)?;
        Ok(tag.to_owned())
    }).collect()
}

fn recovery_refused(error: &str) -> bool {
    matches!(error, ELECTIVE_CAPACITY | KEY_PACKAGE_SLOT_CAPACITY)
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
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    let bytes = scope.store.bytes(METADATA, ACCOUNT, &scope.head.protocol, PROTOCOL_LIMIT)?;
    let authority = RetainedImageAuthority::new(&scope.store.cipher, scope.head.generation, revision);
    let base = RetainedImageBase::open(authority, &scope.head.protocol, &bytes).map_err(|_| corrupt())?;
    let binding = base.account_binding();
    if command.sender_pubkey.as_ref().is_some_and(|sender| sender != &scope.row.account_hex) {
        return Err("sender identity mismatch".into());
    }
    if command.recipient.as_ref().is_some_and(|recipient| recipient != &binding.recipient_hex) {
        return Err("recipient identity mismatch".into());
    }
    Ok((binding.clone(), base.sync_cursors().to_vec()))
}

pub(in crate::durable) async fn ingest_sync(
    sql: &AccountSql, key: [u8; 32], project: &str, row: &Row, plan: &SyncPlan,
    pages: Vec<std::result::Result<Vec<Value>, String>>,
    filter: &marmot_worker_runtime::RelayFilter,
    fail_after_ingress: bool,
) -> Result<Value> {
    let group = parse_group_hex(plan.scoped_group.as_deref().ok_or("scoped sync group is unavailable")?)?;
    let mut anchors = false;
    loop {
        let mut scope = open_scope(sql, key, project, row)?;
        let live = live::Root::open(&mut scope)?;
        if live.replay.get(&hex::encode(group.as_slice())).is_some_and(|pass| !pass.parked)
            || live.has_pending_output(&group, u64::try_from(row.revision).map_err(|_| corrupt())?)?
        {
            return Ok(json!({"stream":plan.stream,"failed":true,"hold":"unowned_ingress","ingested":0}));
        }
        let images = if anchors { ImageSelection::ReplayAnchors(live) } else { ImageSelection::Committed(live) };
        let (session, directories) = open_with_images(&mut scope, &group, images, Vec::new())?;
        let reader = directories.reader()?;
        let attempt = reader.run(&session, async {
            if !sync_matches(&session, plan)? {
                return Ok(json!({"stream":plan.stream,"failed":true,"hold":"stale_page","ingested":0}));
            }
            let result = apply_sync_page(&session, &pages, plan, filter, fail_after_ingress, Some(&group)).await?;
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
