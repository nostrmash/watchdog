//! Inactive retained-image rehearsal on the real MWG5 transaction machinery.
//! The live base and image directories are authenticated by the same head
//! as publication state. Ordinary routes have no selector for this format.
use super::*;
use cgka_traits::storage::MessageStorage;
mod live;
#[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
mod migration;
mod output;
mod replay;
#[cfg(mdk_selected_queries)]
mod custody;
#[cfg(mdk_selected_queries)]
mod partitioned;
#[cfg(mdk_selected_queries)]
mod qualification;
#[cfg(mdk_selected_queries)]
mod recovery;
#[cfg(mdk_selected_queries)]
mod repair;
#[cfg(mdk_selected_queries)]
pub(in crate::durable) use recovery::{ingest_direct, ingest_sync, recover, rejoin, retained_sync_metadata};
#[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
pub(in crate::durable) use migration::retained_migration;
use marmot_worker_runtime::{
    RetainedImageAuthority, RetainedImageBase, RetainedImageDirectory, RetainedImageEdit,
    RetainedImageId, RetainedImageKind, RetainedImageMember, RetainedImageRecord,
};

pub(super) const METADATA: &str = "retained_metadata";
const ROOT: &str = "retained_root_rehearsal";
const DIRECTORY: &str = "retained_directory_rehearsal";
const BODY: &str = "retained_body_rehearsal";
const SOURCE: &str = "retained_mwg5_source_rehearsal";
const RETIRED_SOURCE: &str = "retained_mwg5_source_retirement";
const SOURCE_RETIREMENT_LIMIT: usize = 1024;
const DIRECTORY_BYTES: usize = 32 * 1024 + 30;
// Rehearsal budgets. The final adapter must qualify previously admitted
// larger images and a resumable import.
const IMAGE_BYTES: usize = 512 * 1024;
const MAX_GROUPS: usize = 8;
const MAX_IMAGE_EDITS: usize = 16;

pub(in crate::durable) struct RetainedSyncState {
    pub binding: marmot_worker_runtime::AccountBinding,
    #[cfg(mdk_selected_queries)]
    pub cursors: Vec<marmot_worker_runtime::SyncCursor>,
    #[cfg(mdk_selected_queries)]
    pub joined: Vec<JoinedRoute>,
    #[cfg(mdk_selected_queries)]
    pub groups: Vec<cgka_traits::GroupId>,
    #[cfg(mdk_selected_queries)]
    pub removed_copies: std::collections::BTreeSet<String>,
}

impl Store<'_> {
    pub(in crate::durable) fn retained_sync_state(
        &mut self, row: &Row, head: &Head,
    ) -> Result<RetainedSyncState> {
        let revision = u64::try_from(row.revision).map_err(|_| corrupt())?;
        let bytes = self.bytes(METADATA, ACCOUNT, &head.protocol, PROTOCOL_LIMIT)?;
        let authority = RetainedImageAuthority::new(&self.cipher, head.generation, revision);
        let base = RetainedImageBase::open(authority, &head.protocol, &bytes).map_err(|_| corrupt())?;
        #[cfg(mdk_selected_queries)]
        let joined = base.installed_welcome_routes().map(|(group, welcome, route)| JoinedRoute {
            group: hex::encode(group.as_slice()),
            welcome: hex::encode(welcome.as_slice()),
            route: hex::encode(route),
        }).collect();
        let mut binding = base.account_binding().clone();
        binding.reconcile_roster_routes();
        Ok(RetainedSyncState {
            binding,
            #[cfg(mdk_selected_queries)]
            cursors: base.sync_cursors().to_vec(),
            #[cfg(mdk_selected_queries)]
            joined,
            #[cfg(mdk_selected_queries)]
            groups: base.groups().cloned().collect(),
            #[cfg(mdk_selected_queries)]
            removed_copies: base.removed_copies().map(|group| hex::encode(group.as_slice())).collect(),
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ImageRoot {
    groups: BTreeMap<String, Pointer>,
    legacy_protocol: Pointer,
}

/// Keep the original root commitment for older compatible readers. A small
/// authenticated receipt distinguishes intentional source absence from loss.
pub(in crate::durable::granular) fn source_archive(
    store: &mut Store<'_>, head: &Head,
) -> Result<(Pointer, bool)> {
    let root: ImageRoot = store.read(
        ROOT, ACCOUNT, head.retained_images.as_ref().ok_or_else(corrupt)?, HEAD_LIMIT,
    )?;
    let retired = if let Some((revision, bytes)) = store.raw(RETIRED_SOURCE, ACCOUNT, SOURCE_RETIREMENT_LIMIT + 30)? {
        let source: Pointer = store.cipher.open(
            Store::scope(RETIRED_SOURCE, ACCOUNT, revision), &bytes, SOURCE_RETIREMENT_LIMIT,
        ).map_err(|_| corrupt())?;
        if source != root.legacy_protocol || revision != source.revision {
            return Err(corrupt());
        }
        history::check_absent(store, SOURCE, ACCOUNT)?;
        true
    } else {
        let metadata = store.sql.exec(
            "SELECT revision, length(sealed) FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
            vec![(GENERATION as i64).into(), SOURCE.into(), ACCOUNT.into()],
        ).map_err(|error| error.to_string())?.raw().next().transpose()
            .map_err(|error| error.to_string())?.ok_or_else(corrupt)?;
        if sql_i64(&metadata[0])? != root.legacy_protocol.revision as i64
            || sql_i64(&metadata[1])? != root.legacy_protocol.sealed_bytes as i64
        {
            return Err(corrupt());
        }
        false
    };
    Ok((root.legacy_protocol, retired))
}

/// Runs within the same revision-fenced transaction as scheduled settlement.
pub(in crate::durable::granular) fn retire_source_archive(
    store: &mut Store<'_>, head: &Head,
) -> Result<usize> {
    let (source, retired) = source_archive(store, head)?;
    if retired {
        return Ok(0);
    }
    let live: live::Root = store.read(
        live::LIVE, ACCOUNT, head.live_protocol.as_ref().ok_or_else(corrupt)?, RECORD_LIMIT,
    )?;
    if live.has_active_source_retirement_blockers() {
        return Ok(0);
    }
    let Some(budget) = head.admission_budget else {
        return Ok(0);
    };
    let (allocated, reserve) = resources(store.sql, head)?;
    // Leave room for the retirement receipt, authenticated head and index
    // writes even when immediate page reuse cannot be assumed.
    if budget.saturating_sub(allocated.saturating_add(reserve)) < 32 * 1024 {
        return Ok(0);
    }
    store.bytes(SOURCE, ACCOUNT, &source, PROTOCOL_LIMIT)?;
    let deleted = store.sql.exec(
        "DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ? AND revision = ?",
        vec![(GENERATION as i64).into(), SOURCE.into(), ACCOUNT.into(), (source.revision as i64).into()],
    ).map_err(|error| error.to_string())?.rows_written();
    if deleted != 1 {
        return Err(corrupt());
    }
    store.write(RETIRED_SOURCE, ACCOUNT, source.revision, &source, SOURCE_RETIREMENT_LIMIT)?;
    Ok(source.sealed_bytes)
}

pub(super) enum ProtocolWrite {
    Import {
        source: Pointer,
        sealed: Vec<u8>,
        #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
        prepared: Option<migration::Prepared>,
    },
    Update(ImageDirectories),
    #[cfg(mdk_selected_queries)]
    Live(LiveWrite),
}

#[cfg(mdk_selected_queries)]
pub(super) struct LiveWrite(LiveChange);

#[cfg(mdk_selected_queries)]
pub(super) use recovery::ReceiptWork;
#[cfg(mdk_selected_queries)]
pub(super) use recovery::sync_metadata;

#[cfg(mdk_selected_queries)]
pub(super) enum StagedReceipt {
    New,
    Resume,
    OtherAttempt,
}

#[cfg(mdk_selected_queries)]
pub(super) fn resume_staged_receipt(
    directories: &mut ImageDirectories, store: &mut Store<'_>, group: &cgka_traits::GroupId, receipt: &ReceiptWork,
) -> Result<StagedReceipt> {
    let view = directories.live.as_mut().ok_or_else(corrupt)?;
    let owner = format!("{}{}", recovery::RECEIPT_PREFIX, hex::encode(group.as_slice()));
    let Some(checkpoint) = view.root.recovery_proof(store, &owner)? else { return Ok(StagedReceipt::New) };
    let recovery::SelectorWork::Receipt(previous) = &checkpoint.work else { return Err(corrupt()) };
    if previous.operation != receipt.operation || previous.event != receipt.event {
        return Err("another publication receipt awaits canonical completion in the group".into());
    }
    if previous != receipt {
        return Ok(StagedReceipt::OtherAttempt);
    }
    view.resume_recovery_proof(store, &owner, &checkpoint.work)?;
    Ok(StagedReceipt::Resume)
}

#[cfg(mdk_selected_queries)]
pub(super) fn persist_staged_receipt(
    mut scope: ScopedAccount<'_>, group: &cgka_traits::GroupId, receipt: ReceiptWork,
    proof: &Value, reader: &super::live_messages::Reader,
) -> Result<Trace> {
    let owner = format!("{}{}", recovery::RECEIPT_PREFIX, hex::encode(group.as_slice()));
    reader.collect(&mut scope.store.trace);
    let root = live::Root::open(&mut scope)?;
    let receipt = match root.recovery_proof(&mut scope.store, &owner)? {
        Some(recovery::Checkpoint { work: recovery::SelectorWork::Receipt(previous), .. })
            if previous == receipt => previous,
        None => receipt,
        _ => return Err(corrupt()),
    };
    let work = recovery::SelectorWork::Receipt(receipt);
    let proof = proof["selectorContinuation"].as_str().ok_or_else(corrupt)?.to_owned();
    scope.commit_protocol_change(None, None, None,
        Some(ProtocolWrite::Live(LiveWrite(LiveChange::RecoveryProof(root, owner, recovery::Checkpoint { work, proof, seed: reader.take_convergence_seed() })))))
}

#[cfg(mdk_selected_queries)]
enum LiveChange {
    Custody(live::Root, custody::Queue),
    Supersession(live::Root, cgka_traits::GroupId),
    Drain(live::Root, cgka_traits::GroupId),
    RecoveryProof(live::Root, String, recovery::Checkpoint),
    FinishRecoveryProof(live::Root, String),
    Image(live::Root, partitioned::Change),
}

#[cfg(mdk_selected_queries)]
impl LiveWrite {
    pub(super) fn persist(self, store: &mut Store<'_>, head: &mut Head, revision: u64) -> Result<Pointer> {
        match self.0 {
            LiveChange::Custody(mut root, queue) => {
                root.custody.commit(store, revision, queue)?;
                root.persist(store, revision)
            }
            LiveChange::Supersession(mut root, group) => {
                root.messages.materialize_cutover(store, revision, &group)?;
                root.persist(store, revision)
            }
            LiveChange::RecoveryProof(mut root, owner, checkpoint) => {
                root.persist_recovery_proof(store, revision, owner, checkpoint)?;
                root.persist(store, revision)
            }
            LiveChange::FinishRecoveryProof(mut root, owner) => {
                root.remove_recovery_proof(store, &owner)?;
                root.persist(store, revision)
            }
            LiveChange::Drain(mut root, group) => {
                root.messages.drain_group(store, revision, &group)?;
                root.persist(store, revision)
            }
            LiveChange::Image(mut root, change) => {
                change.persist(&mut root, store, head, revision)?;
                root.persist(store, revision)
            }
        }
    }
}

pub(super) struct ImageDirectories {
    root: ImageRoot,
    previous: Option<Pointer>,
    loaded: HashMap<cgka_traits::GroupId, RetainedImageDirectory>,
    live: Option<live::View>,
    provisional: Option<cgka_traits::GroupId>,
}

pub(super) struct PreparedImageWrite {
    directories: ImageDirectories,
    edits: Vec<RetainedImageEdit>,
    removed: Vec<cgka_traits::GroupId>,
    source: Option<Vec<u8>>,
    live: live::Edit,
    #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
    staged_import: bool,
}

impl ImageDirectories {
    pub(super) fn reader(&self) -> Result<super::live_messages::Reader> {
        self.live.as_ref().map(|view| view.reader.clone()).ok_or_else(corrupt)
    }
}

pub(in crate::durable) async fn retained_rehearsal(
    sql: &AccountSql,
    key: [u8; 32],
    project: &str,
    command: &Command,
) -> Result<Value> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    let input = command
        .message
        .as_ref()
        .and_then(Value::as_object)
        .ok_or("rehearsal input required")?;
    let action = input
        .get("action")
        .and_then(Value::as_str)
        .ok_or("rehearsal action required")?;
    if matches!(action, "preflight" | "import") {
        let mut scope = ScopedAccount::open(sql, key, project, &row)?.ok_or_else(corrupt)?;
        if !scope.head.indexed_outcomes {
            return Err("retained image rehearsal requires MWG5".into());
        }
        if action == "preflight" {
                return preflight(&mut scope, false);
        }
        let revision = u64::try_from(row.revision).map_err(|_| corrupt())?;
        if input.get("sourceRevision").and_then(Value::as_u64) != Some(revision)
            || input.get("sourceGeneration").and_then(Value::as_u64) != Some(scope.head.generation)
        {
            return Err("retained image source revision or generation changed".into());
        }
        let session = scope.protocol()?;
        let source = scope.head.protocol.clone();
        let sealed = scope
            .store
            .bytes("protocol", ACCOUNT, &source, PROTOCOL_LIMIT)?;
        let trace = scope.commit_protocol_change(
            Some(&session),
            None,
            command.fault.as_deref(),
            Some(ProtocolWrite::Import {
                source, sealed,
                #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
                prepared: None,
            }),
        )?;
        return Ok(json!({"imported":true,"trace":trace}));
    }
    if retained_envelope(&row.sealed).is_none() {
        return Err("retained image rehearsal is inactive".into());
    }
    let mut store = Store::new(sql, &key, project, &row)?;
    let head = store.retained_rehearsal_head(&row)?;
    let mut scope = ScopedAccount {
        store,
        row: &row,
        key,
        project,
        head,
        read_only_publication: None,
    };
    let group = parse_group_hex(
        command
            .group_id_hex
            .as_deref()
            .or(command.group_id_hex_camel.as_deref())
            .ok_or("groupIdHex required")?,
    )?;
    let image = input.get("image").and_then(Value::as_str);
    #[cfg(mdk_selected_queries)]
    if action == "capture_full" && input.get("partitioned").and_then(Value::as_bool) == Some(true) {
        return partitioned::schedule(scope, &group, image.ok_or("image name required")?, command.fault.as_deref());
    }
    #[cfg(mdk_selected_queries)]
    if action == "restore_full" {
        let name = image.ok_or("image name required")?;
        if input.get("partitioned").and_then(Value::as_bool) == Some(true)
            || partitioned::is_partitioned(&mut scope, &group, name)?
        {
            return partitioned::schedule_restore(scope, &group, name, command.fault.as_deref());
        }
    }
    let operation = command
        .operation_id
        .as_deref()
        .or(command.operation_id_camel.as_deref());
    let continuation = input.get("selectorContinuation")
        .map(|value| value.as_str().ok_or("invalid selector continuation"))
        .transpose()?;
    #[cfg(mdk_selected_queries)]
    if action == "fixture_publication_attempt" {
        let operation = operation.ok_or("operationId required")?;
        let attempt = input["attemptId"].as_str().ok_or("attemptId required")?;
        let (active, _) = find_operation(&mut scope.store, &row, &scope.head, project, &key, operation)?;
        let (slot, page) = active.ok_or("publication missing")?;
        let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
        let publication = scope.preparation_and_receipt(entry, operation)?;
        if publication.group_id != group {
            return Err("publication belongs to another group".into());
        }
        let receipt: Receipt = scope.store.read_receipt(entry)?;
        let records = match receipt.attempts {
            Some(tree) => tree.indexed_page(&mut scope.store, &entry.key, attempt)?
                .map(|(_, records)| records).unwrap_or_default(),
            None => receipt.fields["publications"].as_array().cloned().ok_or_else(corrupt)?,
        };
        let record = records.iter().find(|record| record["attempt_id"] == attempt);
        return Ok(match record {
            Some(record) => json!({"event":record["event_id"],"destination":record["destination"],"phase":record["phase"]}),
            None => Value::Null,
        });
    }
    if action == "ack" {
        let event = input
            .get("eventId")
            .and_then(Value::as_str)
            .ok_or("eventId required")?;
        let id = input
            .get("attemptId")
            .and_then(Value::as_str)
            .ok_or("attemptId required")?;
        let destination = input
            .get("relay")
            .and_then(Value::as_str)
            .ok_or("relay required")?;
        let result = mutate_open_attempt(
            scope,
            operation.ok_or("operationId required")?,
            AttemptIdentity {
                event,
                id,
                destination,
            },
            AttemptMutation::Receipt {
                outcome: "relay_accepted",
                reason: "",
            },
            false,
            command.fault.as_deref(),
            Some(&group),
            continuation,
            false,
        )
        .await?;
        return match result {
            Some((AttemptMutationResult::Receipt(phase), trace)) => Ok(json!({"phase":phase,"trace":trace})),
            Some((AttemptMutationResult::PendingSelector(progress), _)) => Ok(progress),
            _ => Err(corrupt()),
        };
    }
    let (active, retired) = if let Some(operation) = operation {
        find_operation(
            &mut scope.store,
            &row,
            &scope.head,
            project,
            &key,
            operation,
        )?
    } else {
        (None, None)
    };
    let mut journal = Vec::new();
    if let (Some((slot, page)), Some(operation)) = (active, operation) {
        let entry = page[slot % WIDTH].as_ref().ok_or_else(corrupt)?;
        journal.push(scope.preparation_and_receipt(entry, operation)?);
    }
    let restore_kind = match action {
        "restore" | "restore_full" => Some(RetainedImageKind::Snapshot),
        "restore_checkpoint" => Some(RetainedImageKind::Checkpoint),
        _ => None,
    };
    #[cfg(mdk_selected_queries)]
    let replay_images = if action == "replay_page" {
        let live = live::Root::open(&mut scope)?;
        let revision = u64::try_from(row.revision).map_err(|_| corrupt())?;
        let Some(pass) = live.replay.get(&hex::encode(group.as_slice())).copied() else {
            return Ok(json!({"complete":true,"trace":scope.store.trace}));
        };
        if !pass.valid(live.messages.group_last(&group), revision) {
            return Err(corrupt());
        }
        if live.has_pending_output(&group, revision)? {
            return Ok(json!({"outputPending":true,"replay":pass,"trace":scope.store.trace}));
        }
        if input.get("replayRevision").and_then(Value::as_u64) != Some(pass.revision) {
            return Err("buffered replay pass changed".into());
        }
        if pass.parked {
            return Ok(json!({"parked":true,"replay":pass,"trace":scope.store.trace}));
        }
        Some(ImageSelection::ReplayAnchors(live))
    } else if action == "ingest"
        || (matches!(action, "chat" | "self_update") && journal.is_empty() && retired.is_none())
    {
        let live = live::Root::open(&mut scope)?;
        if let Some(pass) = live.replay.get(&hex::encode(group.as_slice())) {
            let revision = u64::try_from(row.revision).map_err(|_| corrupt())?;
            if !pass.valid(live.messages.group_last(&group), revision) {
                return Err(corrupt());
            }
            if !pass.parked {
                return Err("buffered replay pending for group".into());
            }
        }
        Some(ImageSelection::Committed(live))
    } else {
        None
    };
    #[cfg(not(mdk_selected_queries))]
    let replay_images = None;
    let images = if let Some(kind) = restore_kind {
        ImageSelection::Exact(image.ok_or("image name required")?, kind)
    } else {
        replay_images.unwrap_or(ImageSelection::None)
    };
    let (session, directories) = open_with_images(&mut scope, &group, images, journal)?;
    let reader = directories.reader()?;
    reader.resume_selectors(continuation)?;
    let result = reader.run(&session, async {
    match action {
        #[cfg(mdk_selected_queries)]
        "fixture_selector_history" | "fixture_ingress_markers" => {
            let values = qualification::stage(&session, &group, action, input)?;
            let trace = scope.commit_protocol_change(
                Some(&session), None, command.fault.as_deref(), Some(ProtocolWrite::Update(directories)),
            )?;
            Ok(json!({"markers":values,"trace":trace}))
        }
        #[cfg(mdk_selected_queries)]
        "fixture_deferred_usage" => {
            let (rows, bytes) = qualification::deferred_usage(&session, &group)?;
            reader.collect(&mut scope.store.trace);
            Ok(json!({"rows":rows,"bytes":bytes,"trace":scope.store.trace}))
        }
        #[cfg(mdk_selected_queries)]
        "fixture_staged_welcome" => {
            use cgka_traits::{message::{MessageRecord, MessageState, StoredMessagePayload}, storage::MessageStorage};
            let record: MessageRecord = serde_json::from_value(input["record"].clone()).map_err(|error| error.to_string())?;
            if record.group_id != group || record.epoch.0 != session.epoch(&group).map_err(|error| error.to_string())?
                || record.state != MessageState::Sent
                || !StoredMessagePayload::decode(&record.payload).is_ok_and(|payload| {
                    payload.as_staged_invite_welcome().is_some_and(|(welcome, _)| welcome.id == record.id)
                })
            {
                return Err("fixture needs a staged Welcome of the selected epoch".into());
            }
            session.storage().put_message(&record).map_err(|error| error.to_string())?;
            let trace = scope.commit_protocol_change(
                Some(&session), None, command.fault.as_deref(), Some(ProtocolWrite::Update(directories)),
            )?;
            Ok(json!({"inserted":true,"trace":trace}))
        }
        #[cfg(mdk_selected_queries)]
        "fixture_stage_native_invite" => {
            let operation = operation.ok_or("operationId required")?;
            if retired.is_some() {
                return Err("qualification invite operation was already retired".into());
            }
            session.storage().consult_history(operation, None).map_err(|error| error.to_string())?;
            let events = input.get("packages").and_then(Value::as_array).filter(|events| matches!(events.len(), 32 | 65))
                .ok_or("expected qualification KeyPackages")?;
            let packages = events.iter().map(|event| {
                let author = event["pubkey"].as_str().ok_or("qualification KeyPackage author is required")?;
                Session::key_package_from_relay_event(event, author).map_err(|error| error.to_string())
            }).collect::<Result<Vec<_>>>()?;
            let (message, welcomes) = session.qualification_stage_invite(operation, &group, packages)
                .await.map_err(|error| error.to_string())?;
            let (_, mutations) = session.storage().message_mutations().map_err(|error| error.to_string())?;
            let largest_row = mutations.iter().filter_map(|change| change.current.as_ref()).try_fold(0, |largest, (_, row)| {
                serde_json::to_vec(row).map(|encoded| largest.max(encoded.len()))
            }).map_err(|error| error.to_string())?;
            let prepared = session.storage().publication(operation).map_err(|error| error.to_string())?.ok_or_else(corrupt)?;
            let trace = scope.commit_protocol_change(
                Some(&session), Some(PublicationChange::Admit(prepared)), command.fault.as_deref(),
                Some(ProtocolWrite::Update(directories)),
            ).map_err(|error| format!("native Invite preparation failed with largest serialized message {largest_row} bytes: {error}"))?;
            Ok(json!({"message":message,"messageEventId":Session::message_id_hex(&message),
                "welcomes":welcomes.iter().map(|id| hex::encode(id.as_slice())).collect::<Vec<_>>(),"trace":trace}))
        }
        #[cfg(mdk_selected_queries)]
        "fixture_deferred_write" => {
            qualification::set_deferred_fixture(&session, &group, input)?;
            let (rows, bytes) = qualification::deferred_usage(&session, &group)?;
            let trace = scope.commit_protocol_change(
                Some(&session), None, command.fault.as_deref(), Some(ProtocolWrite::Update(directories)),
            )?;
            Ok(json!({"rows":rows,"bytes":bytes,"trace":trace}))
        }
        "inspect" => {
            let processed = if let Some(value) = input.get("transportId").and_then(Value::as_str) {
                let bytes = hex::decode(value).map_err(|_| "invalid transport identity")?;
                if bytes.len() != 32 {
                    return Err("invalid transport identity".into());
                }
                Some(session.storage().has_processed_transport_id(&cgka_traits::MessageId::new(bytes))
                    .map_err(|error| error.to_string())?)
            } else {
                None
            };
            #[cfg(mdk_selected_queries)]
            let lifecycle = {
                use cgka_traits::storage::GroupStorage;
                let tag = hex::encode(group.as_slice());
                let view = directories.live.as_ref().ok_or_else(corrupt)?;
                json!({
                    "removed":session.storage().get_group(&group).is_ok_and(|group| group.removed),
                    "imageCapture":view.root.image_captures.contains_key(&tag),
                    "imageRestore":view.root.image_restores.contains_key(&tag),
                    "imageReady":view.root.image_restores.get(&tag).is_some_and(|restore| restore.ready),
                    "restoreCleanup":view.root.messages.restore_cleanup_pending(&group),
                    "imageGarbage":view.root.image_garbage.values().any(|work| work.group == tag),
                    "supersession":view.root.messages.cutovers().any(|(_, owner)| owner == tag),
                    "refusedRepair":view.root.repairs.get(&tag),
                    "custody":view.root.custody.contains(&tag)
                })
            };
            #[cfg(not(mdk_selected_queries))]
            let lifecycle = Value::Null;
            #[cfg(mdk_selected_queries)]
            let terminal_cleanup = directories.live.as_ref()
                .is_some_and(|view| view.root.messages.detached_work().next().is_some());
            #[cfg(not(mdk_selected_queries))]
            let terminal_cleanup = false;
            Ok(json!({
            "lifecycle":lifecycle,
            "terminalCleanup":terminal_cleanup,
            "revision":row.revision,
            "syncCursors":session.storage().sync_cursors().map_err(|error| error.to_string())?,
            "processedTransport":processed,
            "snapshots":session.storage().list_group_snapshots(&group).map_err(|error| error.to_string())?,
            "checkpoints":session.storage().list_group_state_checkpoints(&group).map_err(|error| error.to_string())?,
            "epoch":session.epoch(&group).map_err(|error| error.to_string())?,
            "replay":directories.live.as_ref().and_then(|view| view.root.replay.get(&hex::encode(group.as_slice()))),
            "archivedSourceBytes":if source_archive(&mut scope.store, &scope.head)?.1 {
                0
            } else {
                directories.root.legacy_protocol.sealed_bytes
            },
            "databaseBytes":sql.database_bytes()?,
            "trace":scope.store.trace
            }))
        }
        #[cfg(mdk_selected_queries)]
        "fixture_message_arrival" => {
            let id = input.get("id").and_then(Value::as_str).ok_or("message ID required")?;
            let bytes = hex::decode(id).map_err(|_| "invalid message ID")?;
            if bytes.len() != 32 {
                return Err("invalid message ID".into());
            }
            let record = session.storage().live_ordered_message(&cgka_traits::MessageId::new(bytes), &group)
                .map_err(|error| error.to_string())?;
            let root = &directories.live.as_ref().ok_or_else(corrupt)?.root;
            let queue = root.custody.open(&mut scope.store, &hex::encode(group.as_slice()))?;
            let exact = input.get("transport").map(|value| {
                let supplied = serde_json::from_value::<TransportMessage>(value.clone()).map_err(|error| error.to_string())?;
                Ok::<_, String>(record.as_ref().is_some_and(|(_, row)| {
                    cgka_traits::message::StoredMessagePayload::decode(&row.payload)
                        .is_ok_and(|payload| payload.as_raw_transport() == Some(&supplied))
                }))
            }).transpose()?;
            let include_transport = input.get("includeWelcomeTransport").and_then(Value::as_bool) == Some(true);
            let welcome = if input.get("inspectWelcome").and_then(Value::as_bool) == Some(true) {
                use cgka_traits::message::StoredMessagePayload;
                let (_, row) = record.as_ref().ok_or("qualification Welcome is missing")?;
                let decoded = StoredMessagePayload::decode(&row.payload).map_err(|error| error.to_string())?;
                let (message, origin, staged) = match &decoded {
                    StoredMessagePayload::StagedInviteWelcome { message, origin_commit_id, .. } => (message, Some(origin_commit_id), true),
                    StoredMessagePayload::OutboundWelcome { message, origin_commit_id, .. } => (message, origin_commit_id.as_ref(), false),
                    _ => return Err("qualification expected a public Welcome artifact".into()),
                };
                let signed = Session::transport_json(message).map_err(|error| error.to_string())?;
                let serialized = serde_json::to_vec(&signed).map_err(|error| error.to_string())?;
                Some(json!({
                    "event":signed["id"],"origin":origin.map(|id| hex::encode(id.as_slice())),
                    "signedDigest":digest(&serialized),"staged":staged,"devicePackage":decoded.welcome_key_package_ref().map(hex::encode),
                    "packageEvent":decoded.welcome_key_package_event_id().map(|id| hex::encode(id.as_slice())),
                    "deliveryDeadline":decoded.welcome_deliver_until(),"encodedBytes":row.payload.len(),
                    "transport":if include_transport { json!(message) } else { Value::Null },
                }))
            } else {
                None
            };
            Ok(json!({"ordinal":record.as_ref().map(|(ordinal, _)| ordinal),
                "state":record.as_ref().map(|(_, row)| row.state),
                "hasDeferredPeel":record.as_ref().map(|(_, row)| row.deferred_peel.is_some()),
                "custodyOrdinal":queue.original_arrival(id),"exactTransport":exact,
                "welcome":welcome,
                "payloadDigest":input.get("payloadDigest").and_then(|_| record.as_ref().map(|(_, row)| digest(&row.payload)))}))
        }
        "verify_source" => {
            let pointer = &directories.root.legacy_protocol;
            let sealed = scope
                .store
                .bytes(SOURCE, ACCOUNT, pointer, PROTOCOL_LIMIT)?;
            Ok(
                json!({"sourceBytes":sealed.len(),"sourceRevision":pointer.revision,"trace":scope.store.trace}),
            )
        }
        #[cfg(mdk_selected_queries)]
        "replay_page" => {
            let mut directories = directories;
            advance_replay(&session, &group, &mut directories, row.revision, None, None).await?;
            let next = next_revision(&row)?;
            let trace = scope.commit_protocol_change(
                Some(&session), None, command.fault.as_deref(), Some(ProtocolWrite::Update(directories)),
            )?;
            Ok(json!({"committedRevision":next,"trace":trace}))
        }
        "output_page" => {
            let (events, more) = session.pending_output_page(&group).map_err(|error| error.to_string())?;
            Ok(json!({"events": events, "more": more, "trace": scope.store.trace}))
        }
        "ack_output" => {
            let events = serde_json::from_value(input.get("events").cloned().ok_or("output page required")?)
                .map_err(|error| error.to_string())?;
            let acknowledged = session.acknowledge_output_page(&group, events).map_err(|error| error.to_string())?;
            let trace = scope.commit_protocol_change(
                Some(&session), None, command.fault.as_deref(), Some(ProtocolWrite::Update(directories)),
            )?;
            Ok(json!({"acknowledged": acknowledged, "trace": trace}))
        }
        #[cfg(mdk_selected_queries)]
        "fixture_unbind" => {
            let mut binding = session.binding().map_err(|error| error.to_string())?;
            if binding.group_id_hex.as_deref() != Some(&hex::encode(group.as_slice())) {
                return Err("fixture requires the currently bound conversation".into());
            }
            binding.group_id_hex = None;
            binding.nostr_group_hex = None;
            binding.welcome_relays.clear();
            session.storage().set_binding(binding, false).map_err(|error| error.to_string())?;
            scope.commit_protocol_change(Some(&session), None, None, Some(ProtocolWrite::Update(directories)))?;
            Ok(json!({"unbound":true}))
        }
        "forget_local" => {
            #[cfg(mdk_selected_queries)]
            if scope.has_unsettled_group_publication(&hex::encode(group.as_slice()))? {
                return Err("terminal transition has an unsettled publication".into());
            }
            let forgotten = session
                .forget_retained_rehearsal_group(&group)
                .map_err(|error| error.to_string())?;
            if !forgotten {
                return Ok(json!({"forgotten":false,"trace":scope.store.trace}));
            }
            let trace = scope.commit_protocol_change(
                Some(&session),
                None,
                command.fault.as_deref(),
                Some(ProtocolWrite::Update(directories)),
            )?;
            Ok(json!({"forgotten":true,"trace":trace}))
        }
        "capture_state" | "capture_full" | "restore" | "restore_full" | "restore_checkpoint" => {
            let name = image.ok_or("image name required")?;
            let storage = session.storage();
            #[cfg(mdk_selected_queries)]
            if matches!(action, "capture_full" | "restore_full") {
                let view = directories.live.as_ref().ok_or_else(corrupt)?;
                let revision = u64::try_from(row.revision).map_err(|_| corrupt())?;
                if !partitioned::settled(&mut scope, &view.root, &group, revision)? {
                    return Err("full-image operation requires settled group ownership".into());
                }
            }
            match action {
                "capture_state" => storage.create_group_state_snapshot(&group, name),
                "capture_full" => storage.create_group_snapshot(&group, name),
                "restore_full" => storage.rollback_group_to_snapshot(&group, name),
                "restore_checkpoint" => storage.restore_group_state_checkpoint(&group, name),
                _ => storage.rollback_group_state_to_snapshot(&group, name),
            }
            .map_err(|error| error.to_string())?;
            let trace = scope.commit_protocol_change(
                Some(&session),
                None,
                command.fault.as_deref(),
                Some(ProtocolWrite::Update(directories)),
            )?;
            if matches!(action, "capture_state" | "capture_full") {
                Ok(json!({"captured":true,"trace":trace}))
            } else {
                Ok(json!({"restored":true,"trace":trace}))
            }
        }
        "ingest" => {
            let incoming: TransportMessage = serde_json::from_value(
                input.get("transport").cloned().ok_or("transport required")?,
            ).map_err(|error| error.to_string())?;
            let cgka_traits::TransportEnvelope::GroupMessage { transport_group_id } = &incoming.envelope
            else {
                return Err("scoped ingress requires a group message".into());
            };
            let (route, _) = session.conversation_route(&group).map_err(|error| error.to_string())?;
            if hex::encode(transport_group_id) != route {
                return Err("scoped ingress group does not match".into());
            }
            let defer_projection = input.get("deferProjection").and_then(Value::as_bool) == Some(true);
            let id = incoming.id.clone();
            let ingested = session.ingest_in_group(&group, incoming, defer_projection).await.map_err(|error| error.to_string())?;
            #[cfg(mdk_selected_queries)]
            if input.get("fixtureLegacyRefusal") == Some(&Value::Bool(true)) {
                qualification::mark_legacy_refusal(&session, &group, &id)?;
            }
            let retained_raw = if input.get("verifyReplayInput").and_then(Value::as_bool) == Some(true) {
                Some(match session.storage().get_message(&id) {
                    Ok(row) => cgka_traits::message::StoredMessagePayload::decode(&row.payload)
                        .is_ok_and(|payload| payload.as_raw_transport().is_some()),
                    Err(cgka_traits::StorageError::NotFound) => false,
                    Err(error) => return Err(error.to_string()),
                })
            } else { None };
            let trace = scope.commit_protocol_change(
                Some(&session), None, command.fault.as_deref(),
                Some(ProtocolWrite::Update(directories)),
            )?;
            Ok(json!({"chats":ingested.chats,"retainedRaw":retained_raw,"trace":trace}))
        }
        "chat" | "self_update" => {
            let operation = operation.ok_or("operationId required")?;
            session
                .storage()
                .consult_history(operation, retired)
                .map_err(|error| error.to_string())?;
            let retry = session
                .storage()
                .publication(operation)
                .map_err(|error| error.to_string())?
                .is_some();
            let message = if action == "self_update" {
                session
                    .self_update(operation, &group)
                    .await
                    .map(|(message, _)| message)
            } else {
                let text = command.text.as_deref().ok_or("chat text required")?;
                session.send_chat(operation, &group, text).await
            }
            .map_err(|error| error.to_string())?;
            let event_id = Session::message_id_hex(&message);
            if retry {
                reader.collect(&mut scope.store.trace);
                return Ok(
                    json!({"message":message,"messageEventId":event_id,"retry":true,"trace":scope.store.trace}),
                );
            }
            if let Some(name) = image {
                let storage = session.storage();
                if input.get("fullImage").and_then(Value::as_bool) == Some(true) {
                    #[cfg(mdk_selected_queries)]
                    return Err("full-image capture requires settled group ownership".into());
                    #[cfg(not(mdk_selected_queries))]
                    storage.create_group_snapshot(&group, name)
                } else {
                    storage.create_group_state_snapshot(&group, name)
                }
                .map_err(|error| error.to_string())?;
            }
            let prepared = session
                .storage()
                .publication(operation)
                .map_err(|error| error.to_string())?
                .ok_or_else(corrupt)?;
            let trace = scope.commit_protocol_change(
                Some(&session),
                Some(PublicationChange::Admit(prepared)),
                command.fault.as_deref(),
                Some(ProtocolWrite::Update(directories)),
            )?;
            Ok(json!({"message":message,"messageEventId":event_id,"retry":false,"trace":trace}))
        }
        _ => Err("unsupported retained image rehearsal action".into()),
    }
    }).await;
    if let Some(progress) = reader.pending_selectors()? {
        #[cfg(mdk_selected_queries)]
        if progress["convergenceSeed"] == true {
            return Err("multi-page native convergence seed belongs to scheduled recovery".into());
        }
        return Ok(progress);
    }
    result
}

#[cfg(mdk_selected_queries)]
async fn advance_replay(
    session: &Session, group: &cgka_traits::GroupId, directories: &mut ImageDirectories, revision: i64,
    replay: Option<&mut Option<marmot_worker_runtime::ReplayContinuation>>,
    probe_limit: Option<usize>,
) -> Result<(bool, Option<u64>)> {
    let live = directories.live.as_mut().ok_or_else(corrupt)?;
    let tag = hex::encode(group.as_slice());
    let pass = live.root.replay.get(&tag).copied().ok_or_else(corrupt)?;
    if pass.converge {
        use marmot_worker_runtime::ConvergenceStep;
        let (step, probes) = if let Some(replay) = replay {
            let step = session.advance_scoped_replay(group, replay, probe_limit).await.map_err(|error| error.to_string())?;
            if !matches!(step, ConvergenceStep::Continue | ConvergenceStep::Yielded) {
                *replay = None;
            }
            (step, replay.as_ref().map(|work| work.completed_probes()))
        } else {
            (session.advance_scoped_convergence(group).await.map_err(|error| error.to_string())?, None)
        };
        if step == ConvergenceStep::Yielded {
            // Rotate the runnable group like a completed replay page. The
            // current lease can take another slice without waiting for a
            // scheduler tick that might arrive in a cold isolate.
            let pass = live.root.replay.get_mut(&tag).ok_or_else(corrupt)?;
            pass.revision = u64::try_from(revision).map_err(|_| corrupt())?.checked_add(1).ok_or_else(corrupt)?;
            live.replay_dirty = true;
            return Ok((false, probes));
        }
        if step == ConvergenceStep::Continue {
            return Ok((true, None));
        }
        if step == ConvergenceStep::Settled {
            live.settled_convergence = Some(group.clone());
        }
        if live.root.messages.has_buffered_replay(group) {
            let pass = live.root.replay.get_mut(&tag).ok_or_else(corrupt)?;
            pass.converge = false;
            if step == ConvergenceStep::Settled {
                // Keep work beyond the examined boundary, including newly
                // eligible earlier rows. A canonical epoch wake can reset it.
                pass.resume_after_convergence(live.root.messages.group_last(group));
            } else {
                pass.parked = true;
            }
        } else {
            live.root.replay.remove(&tag);
        }
        live.replay_dirty = true;
        return Ok((false, None));
    }
    let progress = session.advance_buffered_replay(group, cgka_traits::storage::BufferedReplayWindow {
        after: pass.after, through: pass.through, rows: 8, bytes: 256 * 1024,
    }).await.map_err(|error| error.to_string())?;
    let next = u64::try_from(revision).map_err(|_| corrupt())?.checked_add(1).ok_or_else(corrupt)?;
    if let Some(value) = pass.advance(progress, live.root.messages.group_last(group), next) {
        live.root.replay.insert(tag, value);
    } else if session.storage().convergence_wakes().map_err(|error| error.to_string())?.contains(group) {
        // Keep the examined boundary when handing off to native convergence.
        // Otherwise replay::update would recreate the pass from ordinal zero.
        live.root.replay.insert(tag, replay::Pass::new(pass.through, pass.through, next));
    } else {
        live.root.replay.remove(&tag);
    }
    live.replay_dirty = true;
    Ok((false, None))
}

fn preflight(scope: &mut ScopedAccount<'_>, staged: bool) -> Result<Value> {
    let next = next_revision(scope.row)?;
    let session = scope.protocol()?;
    let (mut base, records) = session
        .retained_image_import(SealBinding {
            project_id: scope.project,
            account_hex: &scope.row.account_hex,
        })
        .map_err(|error| error.to_string())?;
    let groups = base.groups().count();
    check_envelope(groups, records.len())?;
    let live_records = base.detach_live_records();
    live::check_import(base.groups().cloned(), &live_records, staged)?;
    let base_bytes = base
        .seal(&scope.store.cipher, GENERATION, next)
        .map_err(|error| error.to_string())?
        .len();
    if base_bytes > PROTOCOL_LIMIT {
        return Err("granular protocol capacity exhausted".into());
    }
    let mut image_bytes = 0;
    let mut largest_image = 0;
    for record in &records {
        let size = seal_body(&scope.store.cipher, next, record)?.len();
        image_bytes += size;
        largest_image = largest_image.max(size);
    }
    let (allocated, reserve) = resources(scope.store.sql, &scope.head)?;
    let result = json!({
        "sourceRevision":scope.row.revision,
        "sourceGeneration":scope.head.generation,
        "sourceSealedBytes":scope.head.protocol.sealed_bytes,
        "groupCount":groups,
        "imageCount":records.len(),
        "liveMessageCount":live_records.messages.len(),
        "processedTransportCount":live_records.processed.len(),
        "baseSealedBytes":base_bytes,
        "imageSealedBytes":image_bytes,
        "largestSealedImageBytes":largest_image,
        "sqliteDatabaseBytes":allocated,
        "settlementReserveBytes":reserve,
        "trace":scope.store.trace,
    });
    #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
    let result = if staged {
        let mut result = result;
        result["liveMessageSealedBytes"] = json!(super::live_messages::MessageRoot::import_body_bytes(&scope.store.cipher, next, &live_records.messages)?);
        result["typedOpenMlsSealedBytes"] = json!(live::import_typed_bytes(&scope.store.cipher, next, &live_records)?);
        result["pendingOutputSealedBytes"] = json!(output::import_body_bytes(&scope.store.cipher, next, &live_records.outputs)?);
        result
    } else { result };
    Ok(result)
}

fn check_envelope(groups: usize, edits: usize) -> Result<()> {
    if groups > MAX_GROUPS || edits > MAX_IMAGE_EDITS {
        return Err("retained image rehearsal envelope exceeded".into());
    }
    Ok(())
}

fn seal_body(cipher: &RecordCipher, revision: u64, body: &RetainedImageRecord) -> Result<Vec<u8>> {
    let bytes = body
        .seal(cipher, GENERATION, revision)
        .map_err(|error| error.to_string())?;
    if bytes.len() > IMAGE_BYTES {
        return Err("retained image exceeds rehearsal SQL budget".into());
    }
    Ok(bytes)
}

fn parse_group_hex(text: &str) -> Result<cgka_traits::GroupId> {
    let bytes = hex::decode(text).map_err(|_| "invalid groupIdHex".to_owned())?;
    if bytes.is_empty() || bytes.len() > 64 {
        return Err("invalid groupIdHex".into());
    }
    Ok(cgka_traits::GroupId::new(bytes))
}

enum ImageSelection<'a> {
    None,
    Exact(&'a str, RetainedImageKind),
    #[cfg(mdk_selected_queries)]
    ReplayAnchors(live::Root),
    #[cfg(mdk_selected_queries)]
    Committed(live::Root),
    #[cfg(mdk_selected_queries)]
    WelcomeTarget(live::Root),
}

pub(super) fn open_view(
    scope: &mut ScopedAccount<'_>,
    group: &cgka_traits::GroupId,
) -> Result<(Session, ImageDirectories)> {
    open_with_images(scope, group, ImageSelection::None, Vec::new())
}

#[cfg(mdk_selected_queries)]
pub(super) fn open_new_conversation(scope: &mut ScopedAccount<'_>, group: &GroupId) -> Result<(Session, ImageDirectories)> {
    let live = live::Root::open(scope)?;
    open_with_images(scope, group, ImageSelection::WelcomeTarget(live), Vec::new())
}

pub(super) fn open_publication_view(
    scope: &mut ScopedAccount<'_>, group: &cgka_traits::GroupId, journal: Vec<PreparedPublication>,
    _fresh_admission: bool,
) -> Result<(Session, ImageDirectories)> {
    #[cfg(mdk_selected_queries)]
    {
        let live = live::Root::open(scope)?;
        let tag = hex::encode(group.as_slice());
        let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
        if _fresh_admission && (live.repairs.contains_key(&tag)
            || live.replay.get(&tag).is_some_and(|pass| !pass.parked)
            || live.has_pending_output(group, revision)? || live.custody.contains(&tag))
        {
            return Err("group epoch is unsettled".into());
        }
        return open_with_images(scope, group, ImageSelection::Committed(live), journal);
    }
    #[cfg(not(mdk_selected_queries))]
    open_with_images(scope, group, ImageSelection::None, journal)
}

fn open_with_images(
    scope: &mut ScopedAccount<'_>,
    group: &cgka_traits::GroupId,
    images: ImageSelection<'_>,
    journal: Vec<PreparedPublication>,
) -> Result<(Session, ImageDirectories)> {
    let root: ImageRoot = scope.store.read(
        ROOT,
        ACCOUNT,
        scope.head.retained_images.as_ref().ok_or_else(corrupt)?,
        HEAD_LIMIT,
    )?;
    if root.groups.len() > MAX_GROUPS {
        return Err(corrupt());
    }
    let history = scope.store.history(&scope.head)?;
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    let base_bytes =
        scope
            .store
            .bytes(METADATA, ACCOUNT, &scope.head.protocol, PROTOCOL_LIMIT)?;
    // Bodies are scoped to restoration or the selected replay anchors. Enumerate the bounded
    // directory metadata needed for the current upstream startup contract.
    let mut directory_bytes = Vec::with_capacity(root.groups.len());
    for (name, pointer) in &root.groups {
        directory_bytes.push((
            name,
            pointer,
            scope
                .store
                .bytes(DIRECTORY, name, pointer, DIRECTORY_BYTES)?,
        ));
    }
    let cipher = scope.store.cipher.clone();
    let authority = RetainedImageAuthority::new(&cipher, scope.head.generation, revision);
    let base = RetainedImageBase::open(authority, &scope.head.protocol, &base_bytes)
        .map_err(|_| corrupt())?;
    // The tags are generated by the account-bound cipher from authenticated
    // group ids and must cover the exact live group set.
    let groups = base
        .groups()
        .map(|group| {
            let name = group_key(&scope.store.cipher, group)?;
            Ok((name, group.clone()))
        })
        .collect::<Result<HashMap<_, _>>>()?;
    let mut loaded = HashMap::new();
    let mut proofs = Vec::new();
    for (name, pointer, bytes) in &directory_bytes {
        let group = groups.get(*name).ok_or_else(corrupt)?;
        let verified = RetainedImageDirectory::open(authority, group, pointer, bytes)
            .map_err(|_| corrupt())?;
        loaded.insert(group.clone(), verified.directory().clone());
        proofs.push(verified);
    }
    if loaded.len() != groups.len() {
        return Err(corrupt());
    }
    let mut bodies = Vec::new();
    if let Some(directory) = loaded.get(group) {
        #[cfg(mdk_selected_queries)]
        let checkpoint_floor = match &images {
            ImageSelection::ReplayAnchors(root) if root.replay.get(&hex::encode(group.as_slice()))
                .is_some_and(|pass| pass.converge) => directory.entries.iter()
                    .filter(|member| member.entry.id.kind == RetainedImageKind::Snapshot)
                    .filter_map(|member| marmot_worker_runtime::retained_anchor_epoch_from_snapshot_name(&member.entry.id.name))
                    .min(),
            _ => None,
        };
        for member in &directory.entries {
            let needed = match &images {
                ImageSelection::None => false,
                #[cfg(mdk_selected_queries)]
                ImageSelection::Committed(_) => false,
                #[cfg(mdk_selected_queries)]
                ImageSelection::WelcomeTarget(_) => member.entry.id.kind == RetainedImageKind::Snapshot
                    && marmot_worker_runtime::retained_anchor_epoch_from_snapshot_name(&member.entry.id.name).is_some(),
                ImageSelection::Exact(name, kind) => {
                    member.entry.id.kind == *kind && member.entry.id.name == *name
                }
                #[cfg(mdk_selected_queries)]
                ImageSelection::ReplayAnchors(_) => match member.entry.id.kind {
                    RetainedImageKind::Snapshot => marmot_worker_runtime::retained_anchor_epoch_from_snapshot_name(&member.entry.id.name).is_some(),
                    RetainedImageKind::Checkpoint => member.entry.id.name.starts_with("openmls-own-commit-v1-")
                        && checkpoint_floor.zip(member.entry.checkpoint_epoch).is_some_and(|(floor, epoch)| epoch.0 >= floor),
                },
            };
            if needed {
                let key = body_key(&scope.store.cipher, &member.entry.id)?;
                let bytes = scope.store.bytes(BODY, &key, &member.pointer, IMAGE_BYTES)?;
                bodies.push(RetainedImageRecord::open(authority, member, &bytes).map_err(|_| corrupt())?);
            }
        }
    }
    if matches!(images, ImageSelection::Exact(..)) && bodies.is_empty() {
        return Err("retained image not found".into());
    }
    let known = groups.values().cloned().collect::<std::collections::HashSet<_>>();
    #[cfg(mdk_selected_queries)]
    let provisional = if matches!(&images, ImageSelection::WelcomeTarget(_)) && !known.contains(group) {
        check_envelope(known.len() + 1, 0)?;
        let empty = base.empty_new_group(group).map_err(|_| corrupt())?;
        loaded.insert(group.clone(), empty.directory().clone());
        proofs.push(empty);
        Some(group.clone())
    } else { None };
    #[cfg(not(mdk_selected_queries))]
    let provisional = None;
    let mut opened = std::collections::HashSet::new();
    if known.contains(group) || provisional.is_some() {
        opened.insert(group.clone());
    }
    for tag in base.readiness_groups() {
        let group = parse_group_hex(tag)?;
        if known.contains(&group) {
            opened.insert(group);
        }
    }
    let live_root = match images {
        #[cfg(mdk_selected_queries)]
        ImageSelection::ReplayAnchors(root) | ImageSelection::Committed(root) | ImageSelection::WelcomeTarget(root) => root,
        _ => live::Root::open(scope)?,
    };
    let live = live::View::open(scope, live_root, &known, group, &opened, provisional.is_some())?;
    live.root.messages.validate(groups.values().cloned(), revision)?;
    let live_records = marmot_worker_runtime::LiveProtocolView {
        last_arrival: live.root.messages.last(),
        group_counts: live.root.messages.group_counts(),
        openmls: live.openmls(),
        open_groups: opened,
        output_group: group.clone(),
        outputs: live.outputs.events().cloned().collect(),
    };
    let session = Session::open_live_retained_view(
        &scope.row.account_hex,
        authority,
        base,
        proofs,
        bodies,
        journal,
        live_records,
    )
    .map_err(|error| error.to_string())?;
    let embedded = session
        .storage()
        .history_manifest()
        .map_err(|error| error.to_string())?
        .ok_or_else(corrupt)?;
    if embedded.revision != history.revision
        || embedded.writer != history.writer
        || embedded.buckets != history.buckets
        || parse_floors(&scope.row.floors)? != floor_map(&session)?
    {
        return Err(corrupt());
    }
    hydrate(&session)?;
    scope.store.sql.protect_in_flight_publications(&session)?;
    Ok((
        session,
        ImageDirectories {
            root,
            previous: scope.head.retained_images.clone(),
            loaded,
            live: Some(live),
            provisional,
        },
    ))
}

impl ProtocolWrite {
    #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
    pub(super) fn approved_import_budget(&self) -> Option<u64> {
        match self {
            Self::Import { prepared: Some(prepared), .. } => Some(prepared.budget),
            _ => None,
        }
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn uses_admission_reserve(&self) -> bool {
        match self {
            Self::Live(LiveWrite(LiveChange::Custody(..))) => true,
            Self::Live(LiveWrite(LiveChange::Image(_, partitioned::Change::Begin {..} | partitioned::Change::Append {..}
                | partitioned::Change::BeginRestore {..} | partitioned::Change::AppendRestore {..}))) => true,
            Self::Update(directories) => directories.live.as_ref().and_then(|view| view.custody_edit.as_ref())
                .is_some_and(|queue| queue.admitting),
            _ => false,
        }
    }

    pub(super) fn prepare(
        self,
        session: &Session,
        cipher: &RecordCipher,
        binding: SealBinding<'_>,
        revision: u64,
        change: Option<&PublicationChange>,
    ) -> Result<(Vec<u8>, PreparedImageWrite)> {
        let (base, writes) = match self {
            #[cfg(mdk_selected_queries)]
            Self::Live(_) => return Err(corrupt()),
            Self::Import { source, sealed, #[cfg(all(mdk_selected_queries, marmot_compatible_reader))] prepared } => {
                let (mut base, records) = session
                    .retained_image_import(binding)
                    .map_err(|error| error.to_string())?;
                let loaded = base
                    .groups()
                    .map(|group| {
                        (
                            group.clone(),
                            RetainedImageDirectory {
                                group: group.clone(),
                                entries: Vec::new(),
                            },
                        )
                    })
                    .collect();
                let directories = ImageDirectories {
                    root: ImageRoot {
                        groups: BTreeMap::new(),
                        legacy_protocol: source,
                    },
                    previous: None,
                    loaded,
                    live: None,
                    provisional: None,
                };
                let edits = records
                    .into_iter()
                    .map(|record| RetainedImageEdit::Put(Box::new(record)))
                    .collect();
                let live_records = base.detach_live_records();
                #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
                let staged_import = prepared.is_some();
                #[cfg(not(all(mdk_selected_queries, marmot_compatible_reader)))]
                let staged_import = false;
                live::check_import(base.groups().cloned(), &live_records, staged_import)?;
                #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
                let live = match prepared {
                    Some(prepared) => prepared.finish(live_records)?,
                    None => live::Edit::Import(live_records),
                };
                #[cfg(not(all(mdk_selected_queries, marmot_compatible_reader)))]
                let live = live::Edit::Import(live_records);
                (
                    base,
                    PreparedImageWrite {
                        directories,
                        edits,
                        removed: Vec::new(),
                        source: Some(sealed),
                        live,
                        #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
                        staged_import,
                    },
                )
            }
            Self::Update(mut directories) => {
                let commit = session
                    .storage()
                    .retained_image_commit()
                    .map_err(|error| error.to_string())?;
                match change {
                    Some(PublicationChange::Admit(row))
                        if commit.publications.edited.len() == 1
                            && commit
                                .publications
                                .edited
                                .get(&row.alert_id)
                                .is_some_and(|current| current == row) => {}
                    Some(PublicationChange::Receipt(_)) | None
                        if commit.publications.edited.is_empty() => {}
                    _ => return Err("retained image commit has unbound publication changes".into()),
                }
                let live: std::collections::HashSet<_> = commit.base.groups().cloned().collect();
                if let Some(group) = directories.provisional.take().filter(|group| !live.contains(group)) {
                    directories.loaded.remove(&group);
                }
                if live.iter().any(|group| !directories.loaded.contains_key(group)) {
                    return Err("retained image commit has an unopened group directory".into());
                }
                let removed: Vec<_> = directories
                    .loaded
                    .keys()
                    .filter(|group| !live.contains(*group))
                    .cloned()
                    .collect();
                #[cfg(mdk_selected_queries)]
                if session.storage().detached_message_groups().map_err(|error| error.to_string())?
                    .iter().filter(|group| directories.loaded.contains_key(*group)).cloned().collect::<std::collections::HashSet<_>>()
                    != removed.iter().cloned().collect()
                {
                    return Err("terminal message roots do not match removed group directories".into());
                }
                let mut edits = Vec::new();
                for edit in commit.edits {
                    match edit {
                        // Native branch evaluation can create and delete a trial image in one
                        // operation. A complete authenticated directory proves no durable delete.
                        RetainedImageEdit::Delete(id) if removed.contains(&id.group)
                            || directories.loaded.get(&id.group).is_some_and(|directory|
                                directory.entries.iter().all(|member| member.entry.id != id)) => {}
                        RetainedImageEdit::Put(ref record) if removed.contains(&record.entry.id.group) => {
                            return Err("retained image edit recreates a forgotten group".into());
                        }
                        edit => edits.push(edit),
                    }
                }
                let (last, messages) = session.storage().message_mutations()
                    .map_err(|error| error.to_string())?;
                if commit.live_processed.iter().any(|(_, group)| !live.contains(group)) {
                    return Err(corrupt());
                }
                #[cfg(mdk_selected_queries)]
                let cutover = session.storage().live_supersession().map_err(|error| error.to_string())?;
                #[cfg(mdk_selected_queries)]
                let retire_deferred = session.storage().live_deferred_retirement().map_err(|error| error.to_string())?;
                #[cfg(mdk_selected_queries)]
                if let Some(group) = &retire_deferred {
                    use cgka_traits::storage::GroupStorage;
                    let state = session.storage().get_group(group).map_err(|error| error.to_string())?;
                    if !live.contains(group) || !state.is_terminal() {
                        return Err("deferred retirement requires a terminal group".into());
                    }
                }
                #[cfg(mdk_selected_queries)]
                if let Some(draft) = cutover.as_ref() {
                    use cgka_traits::storage::GroupStorage;
                    let group = draft.group.as_ref().ok_or_else(corrupt)?;
                    let storage = session.storage();
                    let installed = storage.get_group(group).map_err(|error| error.to_string())?;
                    let admission = storage.invitation_admission(group).map_err(|error| error.to_string())?
                        .ok_or_else(corrupt)?;
                    if !live.contains(group) || installed.removed || installed.unrecoverable
                        || installed.epoch != installed.local_copy_install_epoch
                        || admission.via_welcome.as_ref() != Some(&draft.welcome)
                        || (!draft.discard_fork && draft.before_epoch != installed.local_copy_install_epoch.0)
                    {
                        return Err("supersession is not bound to the installed Welcome".into());
                    }
                }
                #[cfg(mdk_selected_queries)]
                let repair = if let Some((group, floor)) = session.storage().live_refused_repair().map_err(|error| error.to_string())? {
                    let view = directories.live.as_ref().ok_or_else(corrupt)?;
                    let through = view.root.messages.group_last(&group);
                    let source = u64::try_from(view.reader.revision()).map_err(|_| corrupt())?;
                    Some((group.clone(), repair::Pass::start(session, &group, floor, through, source)?))
                } else {
                    None
                };
                let live = live::Edit::Update {
                    view: directories.live.take().ok_or_else(corrupt)?,
                    last,
                    messages,
                    openmls: commit.live_openmls.ok_or_else(corrupt)?,
                    outputs: commit.live_outputs,
                    processed: commit.live_processed,
                    ingress: commit.live_ingress,
                    processed_wipes: commit.processed_wipes,
                    replay_wakes: session.storage().buffered_replay_wakes().map_err(|error| error.to_string())?,
                    convergence_wakes: session.storage().convergence_wakes().map_err(|error| error.to_string())?,
                    removed_groups: removed.clone(),
                    #[cfg(mdk_selected_queries)]
                    cutover,
                    #[cfg(mdk_selected_queries)]
                    welcome_transition: session.storage().live_welcome_transition().map_err(|error| error.to_string())?,
                    #[cfg(mdk_selected_queries)]
                    retire_deferred,
                    #[cfg(mdk_selected_queries)]
                    repair,
                    #[cfg(mdk_selected_queries)]
                    releases: session.storage().live_message_releases().map_err(|error| error.to_string())?,
                };
                (
                    commit.base,
                    PreparedImageWrite {
                        directories,
                        edits,
                        removed,
                        source: None,
                        live,
                        #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
                        staged_import: false,
                    },
                )
            }
        };
        check_envelope(writes.directories.loaded.len(), writes.edits.len())?;
        let bytes = base
            .seal(cipher, GENERATION, revision)
            .map_err(|error| error.to_string())?;
        Ok((bytes, writes))
    }
}

impl PreparedImageWrite {
    pub(super) fn persist(
        mut self, store: &mut Store<'_>, revision: u64, old_live: Option<Pointer>,
    ) -> Result<(Pointer, Pointer)> {
        if let Some(source) = self.source {
            let expected = &self.directories.root.legacy_protocol;
            if !expected.matches(expected.revision, &source) {
                return Err(corrupt());
            }
            // Keep the original encrypted source under a separate authenticated
            // pointer. No live operation opens it once the image root is selected.
            let saved = store.write_raw(SOURCE, ACCOUNT, expected.revision, source)?;
            if &saved != expected {
                return Err(corrupt());
            }
            // The archive retains the exact source. Remove its former live
            // location in the same inactive promotion transaction.
            store.sql.exec(
                "DELETE FROM marmot_granular WHERE generation = ? AND family = 'protocol' AND name = ?",
                vec![(GENERATION as i64).into(), ACCOUNT.into()],
            ).map_err(|error| error.to_string())?;
            #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
            if self.staged_import {
                live::remove(store, migration::STAGE, ACCOUNT)?;
            }
        }
        let mut changed = std::collections::HashSet::new();
        for group in self.directories.loaded.keys() {
            if !self
                .directories
                .root
                .groups
                .contains_key(&group_key(&store.cipher, group)?)
            {
                changed.insert(group.clone());
            }
        }
        for edit in self.edits {
            let id = match &edit {
                RetainedImageEdit::Put(body) => &body.entry.id,
                RetainedImageEdit::Delete(id) => id,
            };
            let directory = self
                .directories
                .loaded
                .get_mut(&id.group)
                .ok_or_else(corrupt)?;
            let name = body_key(&store.cipher, id)?;
            changed.insert(id.group.clone());
            #[cfg(mdk_selected_queries)]
            if let Some(old) = directory.entries.iter().find(|entry| entry.entry.id == *id) {
                if let Some(work) = partitioned::Garbage::take(store, revision, old)? {
                    self.live.retire_image(work)?;
                }
            }
            directory.entries.retain(|entry| entry.entry.id != *id);
            match edit {
                RetainedImageEdit::Put(body) => {
                    let bytes = seal_body(&store.cipher, revision, &body)?;
                    let pointer = store.write_raw(BODY, &name, revision, bytes)?;
                    directory.entries.push(RetainedImageMember {
                        entry: body.entry,
                        pointer,
                        messages: None,
                    });
                }
                RetainedImageEdit::Delete(_) => {
                    store.sql.exec("DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
                        vec![(GENERATION as i64).into(), BODY.into(), name.into()])
                        .map_err(|error| error.to_string())?;
                }
            }
        }
        for group in &self.removed {
            let directory = self.directories.loaded.remove(group).ok_or_else(corrupt)?;
            // Directory validation bounds these exact deletions by the
            // native per-group image limit. Body materialization is unnecessary.
            for member in directory.entries {
                #[cfg(mdk_selected_queries)]
                if let Some(work) = partitioned::Garbage::take(store, revision, &member)? {
                    self.live.retire_image(work)?;
                }
                let name = body_key(&store.cipher, &member.entry.id)?;
                store.sql.exec(
                    "DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
                    vec![(GENERATION as i64).into(), BODY.into(), name.into()],
                ).map_err(|error| error.to_string())?;
            }
            let name = group_key(&store.cipher, group)?;
            self.directories.root.groups.remove(&name).ok_or_else(corrupt)?;
            changed.remove(group);
            store.sql.exec(
                "DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
                vec![(GENERATION as i64).into(), DIRECTORY.into(), name.into()],
            ).map_err(|error| error.to_string())?;
        }
        let live = self.live.persist(store, revision, old_live)?;
        if changed.is_empty() && self.removed.is_empty() {
            if let Some(previous) = self.directories.previous {
                return Ok((previous, live));
            }
        }
        for group in changed {
            let directory = self.directories.loaded.get(&group).ok_or_else(corrupt)?;
            let name = group_key(&store.cipher, &group)?;
            let bytes = directory
                .seal(&store.cipher, GENERATION, revision)
                .map_err(|error| error.to_string())?;
            let pointer = store.write_raw(DIRECTORY, &name, revision, bytes)?;
            self.directories.root.groups.insert(name, pointer);
        }
        store.write(ROOT, ACCOUNT, revision, &self.directories.root, HEAD_LIMIT).map(|images| (images, live))
    }
}

fn group_key(cipher: &RecordCipher, group: &cgka_traits::GroupId) -> Result<String> {
    cipher
        .operation_key(&format!(
            "retained-directory:{}",
            hex::encode(group.as_slice())
        ))
        .map_err(|error| error.to_string())
}

fn body_key(cipher: &RecordCipher, id: &RetainedImageId) -> Result<String> {
    let identity = serde_json::to_string(id).map_err(|_| corrupt())?;
    cipher
        .operation_key(&format!("retained-image:{identity}"))
        .map_err(|error| error.to_string())
}
