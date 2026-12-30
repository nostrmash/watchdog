//! The commands a sender accepts. Each one runs against an open session inside
//! the concurrency gate and returns the response body; relay I/O happens later.

use super::*;

/// Runs one command against an open session and returns its response body.
pub(super) async fn dispatch(
    session: &Session,
    project: &str,
    allow_loopback: bool,
    command: &Command,
) -> std::result::Result<Value, GateFailure> {
    let operation_id = command
        .operation_id
        .clone()
        .or(command.operation_id_camel.clone());
    if matches!(command.op.as_str(), "onboard" | "init" | "create_group" | "send" | "deliver" | "self_update")
        && matches!(operation_id.as_deref(), Some(KEY_PACKAGE_OPERATION | KEY_PACKAGE_RECOVERY))
    {
        return Err("operation id is reserved for KeyPackage maintenance".into());
    }
    if matches!(command.op.as_str(), "send" | "deliver" | "migrate_test") {
        return op_send(session, project, command, operation_id, &mut LegacyMigrationEvidence).await;
    }
    let project_field = command
        .project_id
        .clone()
        .or(command.project_id_camel.clone());
    match command.op.as_str() {
        "onboard" | "init" => op_onboard(session, project, allow_loopback, command, operation_id, project_field),
        "key_package" | "maintain" => op_key_package(session).await,
        "create_group" => op_create_group(session, allow_loopback, command, operation_id).await,
        "join_welcome" => op_join_welcome(session, command).await,
        "ingest" => op_ingest(session, command).await,
        "migrate_cancel" => op_migrate_cancel(session, command, &mut LegacyMigrationEvidence),
        "migrate_commit" => op_migrate_commit(session, command, &mut LegacyMigrationEvidence),
        "roster_prepare" => op_roster_prepare(session, allow_loopback, command, operation_id, None, None).await,
        "roster_commit" => op_roster_commit(session, operation_id),
        "roster_cancel" => op_roster_cancel(session, operation_id, None),
        "roster_test" => op_roster_test(session, command, operation_id).await,
        "self_update" => op_self_update(session, command, operation_id).await,
        "ack" | "confirm" => op_acknowledge_synthetic(session, allow_loopback, command, operation_id).await,
        "publication" => op_stored_publication(session, operation_id),
        "reconcile" => op_reconcile(session, project, operation_id),
        "readiness" => op_readiness(session, project, command),
        "stage_push" => op_stage_push(session, allow_loopback, command, operation_id).await,
        other => Err(format!("unknown operation {other}")),
    }.map_err(GateFailure::from)
}

/// Binds the account to its project and recipient.
fn op_onboard(session: &Session, project: &str, allow_loopback: bool, command: &Command, operation_id: Option<String>, project_field: Option<String>) -> std::result::Result<Value, String> {
    let requested = project_field.unwrap_or_else(|| project.to_owned());
    if requested != project {
        return Err("project id does not match the durable object".into());
    }
    let operation = operation_id.ok_or("operationId is required")?;
    let recipient = command.recipient.clone().unwrap_or_default();
    if !valid_name(&operation) || recipient.len() != 64 {
        return Err("onboarding identity is invalid".into());
    }
    if !command.relays.is_empty() {
        relay::validate_relays(&command.relays, allow_loopback)?;
    }
    if !command.extra_recipients.is_empty()
        && command.conversation.mode != marmot_worker_runtime::MarmotConversationMode::Group
    {
        return Err("multiple recipient accounts require an explicit group".into());
    }
    let reused = session
        .configure(project, &recipient, &command.relays, command.replace)
        .map_err(|error| error.to_string())?;
    if !command.extra_recipients.is_empty() {
        command.conversation.validate()?;
        session
            .note_explicit_members(&command.extra_recipients)
            .map_err(|error| error.to_string())?;
    }
    Ok(outcome(
        &operation,
        "not_submitted",
        None,
        "not_required",
        None,
        "onboarding",
        true,
        json!({
            "reused": reused,
            "pubkey": session.public_key_hex(),
            "projectId": project
        }),
    ))
}

/// Returns the stored key package event for publication.
async fn op_key_package(session: &Session) -> std::result::Result<Value, String> {
    let (operation, event) = session
        .ensure_key_package_publication()
        .await
        .map_err(|error| error.to_string())?;
    let bytes_hex = Session::encoded_package_hex(&event).map_err(|error| error.to_string())?;
    Ok(json!({
        "ok": true,
        "operationId": operation,
        "bytesHex": bytes_hex,
        "protocolProfile": "current",
        "pubkey": session.public_key_hex(),
        "event": event,
        "maintenance": "republish_stored_key_package"
    }))
}

/// Creates a group from decoded member packages and returns its welcomes.
async fn op_create_group(session: &Session, allow_loopback: bool, command: &Command, operation_id: Option<String>) -> std::result::Result<Value, String> {
    let operation = operation_id.ok_or("operationId is required")?;
    relay::validate_relays(&command.relays, allow_loopback)?;
    let members = decode_members(&command.members)?;
    let name = command.name.clone().unwrap_or_else(|| "watchdog".into());
    let (group_id, welcomes) = session
        .create_group(&operation, &name, members, command.relays.clone())
        .await
        .map_err(|error| error.to_string())?;
    Ok(outcome(
        &operation,
        "accepted_pending",
        welcomes.first().map(Session::message_id_hex),
        "not_required",
        None,
        "prepared_welcome",
        false,
        json!({
            "groupIdHex": hex::encode(group_id.as_slice()),
            "welcomes": welcomes
        }),
    ))
}

/// Joins the group a welcome invites this account to.
async fn op_join_welcome(session: &Session, command: &Command) -> std::result::Result<Value, String> {
    let welcome = decode_message(command.welcome.clone())?;
    session
        .join_welcome(welcome)
        .await
        .map_err(|error| error.to_string())?;
    Ok(json!({"joined": true}))
}

/// Processes one group message and returns the chats it carried.
async fn op_ingest(session: &Session, command: &Command) -> std::result::Result<Value, String> {
    let message = decode_message(command.message.clone())?;
    let chats = session.ingest(message).await.map_err(|error| error.to_string())?;
    Ok(json!({"chats": chats}))
}

pub(super) trait MigrationEvidence {
    fn test_pending(&mut self, session: &Session, operation: &str) -> std::result::Result<bool, String>;
    fn test_accepted(&mut self, session: &Session, operation: &str, target: &GroupId) -> std::result::Result<bool, String>;
    fn target_ready(&mut self, session: &Session, saved: &ConversationMigration, target: &GroupId) -> std::result::Result<bool, String>;
    fn source_pending(&mut self, session: &Session, source: &str) -> std::result::Result<bool, String>;
}

struct LegacyMigrationEvidence;

impl MigrationEvidence for LegacyMigrationEvidence {
    fn test_pending(&mut self, session: &Session, operation: &str) -> std::result::Result<bool, String> {
        Ok(session.storage().publication(operation).map_err(|error| error.to_string())?
            .is_some_and(|row| !row.settled()))
    }

    fn test_accepted(&mut self, session: &Session, operation: &str, target: &GroupId) -> std::result::Result<bool, String> {
        if let Some(row) = session.storage().publication(operation).map_err(|error| error.to_string())? {
            Ok(&row.group_id == target && row.message_phase == "relay_accepted"
                && row.push_phase == "relay_accepted" && row.settled())
        } else {
            accepted_retired_migration_test(session, operation, target)
        }
    }

    fn target_ready(&mut self, session: &Session, saved: &ConversationMigration, target: &GroupId) -> std::result::Result<bool, String> {
        migration_target_ready(session, saved, target)
    }

    fn source_pending(&mut self, session: &Session, source: &str) -> std::result::Result<bool, String> {
        session.storage().group_has_unsettled_publications(source).map_err(|error| error.to_string())
    }
}

pub(super) fn accepted_retired_migration_test(
    session: &Session, operation: &str, target: &GroupId,
) -> std::result::Result<bool, String> {
    Ok(session.storage().tombstone(operation).map_err(|error| error.to_string())?.is_some_and(|row| {
        &row.group_id == target && row.message_phase == "relay_accepted" && row.push_phase == "relay_accepted"
    }))
}

/// Cancels a pending migration unless its test message is still in flight.
pub(super) fn op_migrate_cancel(
    session: &Session, command: &Command, evidence: &mut impl MigrationEvidence,
) -> std::result::Result<Value, String> {
    let id = migration_id(command)?;
    let mut binding = session.binding().map_err(|error| error.to_string())?;
    let saved = binding.migrations.get_mut(id).ok_or("migration has not been prepared")?;
    if !saved.pending() {
        return Ok(migration_view(id, saved));
    }
    if evidence.test_pending(session, &migration_test_id(id))? {
        let mut view = migration_view(id, saved);
        view["blockedBy"] = json!("migration_test_pending");
        return Ok(view);
    }
    saved.cancelled = true;
    let response = migration_view(id, saved);
    session.storage().set_binding(binding, false).map_err(|error| error.to_string())?;
    Ok(response)
}

/// Cuts over to the migration target once its test was accepted and the source is drained.
pub(super) fn op_migrate_commit(
    session: &Session, command: &Command, evidence: &mut impl MigrationEvidence,
) -> std::result::Result<Value, String> {
    let id = migration_id(command)?;
    let mut binding = session.binding().map_err(|error| error.to_string())?;
    let saved = binding.migrations.get(id).cloned().ok_or("migration has not been prepared")?;
    if !saved.pending() {
        return Ok(migration_view(id, &saved));
    }
    if id.starts_with("roster:") {
        return Err("roster transition is committed separately".into());
    }
    if binding.group_id_hex.as_deref() != Some(saved.source_group.as_str()) {
        return Err("active conversation changed".into());
    }
    let target = validate_target_profile(session, &saved, &command.conversation)?;
    let test = migration_test_id(id);
    let accepted = evidence.test_accepted(session, &test, &target)?;
    let blocked = if !evidence.target_ready(session, &saved, &target)? {
        Some("migration_target_not_ready")
    } else if !accepted {
        Some("migration_test_pending")
    } else if evidence.source_pending(session, &saved.source_group)? {
        Some("source_operations_pending")
    } else {
        None
    };
    if let Some(blocked) = blocked {
        let mut view = migration_view(id, &saved);
        view["blockedBy"] = json!(blocked);
        return Ok(view);
    }
    let mut saved = saved;
    saved.committed = true;
    binding.group_id_hex = Some(saved.target_group.clone());
    binding.nostr_group_hex = Some(saved.target_route.clone());
    binding.welcome_relays.clone_from(&saved.welcome_relays);
    binding.migrations.insert(id.to_owned(), saved.clone());
    session.storage().set_binding(binding, false).map_err(|error| error.to_string())?;
    Ok(migration_view(id, &saved))
}

pub(super) type PublicationPresence<'a> =
    &'a dyn Fn(&str) -> std::result::Result<bool, marmot_worker_runtime::SessionError>;

pub(super) async fn op_roster_prepare(
    session: &Session,
    allow_loopback: bool,
    command: &Command,
    operation_id: Option<String>,
    presence: Option<PublicationPresence<'_>>,
    _scoped: Option<(&GroupId, &str, bool)>,
) -> std::result::Result<Value, String> {
    let operation = operation_id.ok_or("operationId is required")?;
    relay::validate_relays(&command.relays, allow_loopback)?;
    if command.roster.is_empty() {
        return Err("roster is required".into());
    }
    let members = decode_members(&command.members)?;
    let name = command.name.clone().unwrap_or_else(|| "watchdog".into());
    #[cfg(mdk_selected_queries)]
    if let Some((target, source, direct)) = _scoped {
        let presence = presence.ok_or("scoped roster publication evidence is required")?;
        let (group, welcomes) = session.prepare_scoped_roster(
            &operation, &name, &command.roster, members, command.relays.clone(), presence, target, source, direct,
        ).await.map_err(|error| error.to_string())?;
        return Ok(roster_prepared(operation, group, welcomes));
    }
    let (group_id, welcomes) = match presence {
        Some(presence) => session
            .prepare_roster_with_presence(&operation, &name, &command.roster, members, command.relays.clone(), presence)
            .await,
        None => session
            .prepare_roster_transition(&operation, &name, &command.roster, members, command.relays.clone())
            .await,
    }.map_err(|error| error.to_string())?;
    Ok(roster_prepared(operation, group_id, welcomes))
}

fn roster_prepared(operation: String, group_id: GroupId, welcomes: Vec<TransportMessage>) -> Value {
    json!({
        "ok": true,
        "operationId": operation,
        "groupIdHex": hex::encode(group_id.as_slice()),
        "welcomes": welcomes,
        "removalRevokesDecryptedMessages": false
    })
}

fn op_roster_commit(session: &Session, operation_id: Option<String>) -> std::result::Result<Value, String> {
    let operation = operation_id.ok_or("operationId is required")?;
    session.commit_roster_transition(&operation).map_err(|error| error.to_string())?;
    let binding = session.binding().map_err(|error| error.to_string())?;
    Ok(json!({
        "ok": true,
        "operationId": operation,
        "groupIdHex": binding.group_id_hex,
        "membershipGeneration": binding.membership_generation,
        "recipients": std::iter::once(binding.recipient_hex.clone())
            .chain(binding.extra_recipients.iter().cloned())
            .collect::<Vec<_>>(),
        "removalRevokesDecryptedMessages": false
    }))
}

pub(super) fn op_roster_cancel(
    session: &Session,
    operation_id: Option<String>,
    presence: Option<PublicationPresence<'_>>,
) -> std::result::Result<Value, String> {
    let operation = operation_id.ok_or("operationId is required")?;
    match presence {
        Some(presence) => session.cancel_roster_with_presence(&operation, presence),
        None => session.cancel_roster_transition(&operation),
    }.map_err(|error| error.to_string())?;
    Ok(json!({"ok": true, "operationId": operation, "cancelled": true}))
}

async fn op_roster_test(
    session: &Session,
    command: &Command,
    operation_id: Option<String>,
) -> std::result::Result<Value, String> {
    let operation = operation_id.ok_or("operationId is required")?;
    let text = command.text.clone().unwrap_or_else(|| format!("Watchdog roster transition test ({operation})."));
    let message = session.send_roster_test(&operation, &text).await.map_err(|error| error.to_string())?;
    Ok(json!({
        "ok": true,
        "operationId": marmot_worker_runtime::roster_test_id(&operation),
        "message": message
    }))
}

/// Prepares a chat message: a direct send, a routed delivery, or a migration test.
pub(super) async fn op_send(
    session: &Session, project: &str, command: &Command, operation_id: Option<String>,
    evidence: &mut impl MigrationEvidence,
) -> std::result::Result<Value, GateFailure> {
    let operation = operation_id.ok_or("operationId is required")?;
    if matches!(operation.as_str(), marmot_worker_runtime::KEY_PACKAGE_OPERATION | marmot_worker_runtime::KEY_PACKAGE_RECOVERY) {
        return Err("operation id is reserved for KeyPackage maintenance".into());
    }
    let (operation, group_id, text) = if command.op == "migrate_test" {
        let id = migration_id(command)?;
        let binding = session.binding().map_err(|error| error.to_string())?;
        let saved = binding.migrations.get(id).ok_or("migration has not been prepared")?;
        if !saved.pending() {
            return Ok(migration_view(id, saved));
        }
        let target = validate_target_profile(session, saved, &command.conversation)?;
        if !evidence.target_ready(session, saved, &target)? {
            let mut view = migration_view(id, saved);
            view["blockedBy"] = json!("migration_target_not_ready");
            return Ok(view);
        }
        (migration_test_id(id), target, format!("Watchdog {project} conversation migration test ({id})."))
    } else {
        if operation.starts_with("migration-test:") {
            return Err("operation id is reserved for migration".into());
        }
        let group_id = if command.op == "deliver" {
            // A retry of an admitted operation retains its original group
            // after cutover, even if the caller lost the admission reply.
            if let Some(row) = session.storage().publication(&operation).map_err(|error| error.to_string())? {
                row.group_id
            } else if let Some(row) = session.storage().tombstone(&operation).map_err(|error| error.to_string())? {
                row.group_id
            } else {
                decode_group(session.binding().map_err(|error| error.to_string())?.group_id_hex)?
            }
        } else {
            decode_group(command.group_id_hex.clone().or(command.group_id_hex_camel.clone()))?
        };
        (operation, group_id, command.text.clone().unwrap_or_default())
    };
    if text.len() > 16 * 1024 {
        return Err("alert text is too large".into());
    }
    let prepared = match session.prepare_chat(&operation, &group_id, &text).await {
        Ok(prepared) => prepared,
        Err(marmot_worker_runtime::SessionError::Retired(_)) => {
            return retired_outcome(session, &operation).map_err(GateFailure::from);
        }
        Err(error) => {
            let (check, reason) = error.admission_observation();
            return Err(GateFailure::observed(error.to_string(), check, reason));
        }
    };
    let message = prepared.message;
    let stored = session
        .storage()
        .publication(&operation)
        .map_err(|error| error.to_string())?
        .ok_or("publication missing after send")?;
    Ok(outcome(
        &operation,
        &stored.message_phase,
        Some(Session::message_id_hex(&message)),
        &stored.push_phase,
        stored.push_event_id.clone(),
        "prepared_message",
        false,
        with_counters(
            json!({
                "message": message,
                "groupIdHex": hex::encode(group_id.as_slice()),
                "skippedNotificationOutputs": prepared.skipped_notification_outputs
            }),
            stored.message_attempts,
            stored.push_attempts,
            stored.started_at_ms,
        ),
    ))
}

/// Prepares a self-update commit for the group.
async fn op_self_update(session: &Session, command: &Command, operation_id: Option<String>) -> std::result::Result<Value, String> {
    let operation = operation_id.ok_or("operationId is required")?;
    let group_id = decode_group(command.group_id_hex.clone().or(command.group_id_hex_camel.clone()))?;
    let (message, pending) = session
        .self_update(&operation, &group_id)
        .await
        .map_err(|error| error.to_string())?;
    Ok(outcome(
        &operation,
        "accepted_pending",
        Some(Session::message_id_hex(&message)),
        "not_required",
        None,
        "prepared_commit",
        false,
        json!({"pending": pending, "message": message}),
    ))
}

/// Records a synthetic relay acknowledgement. Loopback tests only.
async fn op_acknowledge_synthetic(session: &Session, allow_loopback: bool, command: &Command, operation_id: Option<String>) -> std::result::Result<Value, String> {
    if !allow_loopback {
        return Err("synthetic acknowledgement is test-only".into());
    }
    let operation = operation_id.ok_or("operationId is required")?;
    let accepted = command.accepted.unwrap_or(true);
    session
        .note_publication(&operation, accepted)
        .await
        .map_err(|error| error.to_string())?;
    let stored = session
        .storage()
        .publication(&operation)
        .map_err(|error| error.to_string())?
        .ok_or("publication missing")?;
    Ok(outcome(
        &operation,
        &stored.message_phase,
        Some(Session::message_id_hex(&stored.message)),
        &stored.push_phase,
        stored.push_event_id.clone(),
        "publication_recorded",
        stored.message_phase == "relay_accepted" || stored.message_phase == "rejected",
        with_counters(json!({}), stored.message_attempts, stored.push_attempts, stored.started_at_ms),
    ))
}

/// Reports the stored publication for an operation.
fn op_stored_publication(session: &Session, operation_id: Option<String>) -> std::result::Result<Value, String> {
    let operation = operation_id.ok_or("operationId is required")?;
    let stored = session
        .storage()
        .publication(&operation)
        .map_err(|error| error.to_string())?
        .ok_or("publication missing")?;
    Ok(stored_publication(&stored))
}

pub(super) fn stored_publication(stored: &marmot_worker_runtime::PreparedPublication) -> Value {
    outcome(
        &stored.alert_id,
        &stored.message_phase,
        Some(Session::message_id_hex(&stored.message)),
        &stored.push_phase,
        stored.push_event_id.clone(),
        "stored_publication",
        stored.message_phase == "relay_accepted",
        with_counters(
            json!({
                "message": stored.message,
                "groupIdHex": hex::encode(stored.group_id.as_slice())
            }),
            stored.message_attempts,
            stored.push_attempts,
            stored.started_at_ms,
        ),
    )
}

/// Reports what is known about an operation without sending anything.
fn op_reconcile(session: &Session, project: &str, operation_id: Option<String>) -> std::result::Result<Value, String> {
    let operation = operation_id.ok_or("operationId is required")?;
    if let Some(stored) = session
        .storage()
        .publication(&operation)
        .map_err(|error| error.to_string())?
    {
        return Ok(reconciliation_outcome(&operation, ReconciliationEvidence {
            message: stored.message,
            message_phase: stored.message_phase,
            push_phase: stored.push_phase,
            push_event_id: stored.push_event_id,
            message_attempts: stored.message_attempts,
            push_attempts: stored.push_attempts,
            started_at_ms: stored.started_at_ms,
        }));
    }
    if session.storage().tombstone(&operation).map_err(|error| error.to_string())?.is_some() {
        return retired_outcome(session, &operation);
    }
    Ok(json!({
        "ok": true,
        "projectId": project,
        "operationId": operation,
        "admission": "absent",
        "disposition": "reconcile"
    }))
}

/// The committed preparation and receipt fields needed to reconcile one
/// publication. Historical attempts are consulted by the subsequent mutation.
#[derive(Deserialize)]
pub(super) struct ReconciliationEvidence {
    pub message: TransportMessage,
    pub message_phase: String,
    pub push_phase: String,
    pub push_event_id: Option<String>,
    pub message_attempts: u64,
    pub push_attempts: u64,
    pub started_at_ms: u64,
}

pub(super) fn reconciliation_outcome(operation: &str, evidence: ReconciliationEvidence) -> Value {
    outcome(
        operation,
        &evidence.message_phase,
        Some(Session::message_id_hex(&evidence.message)),
        &evidence.push_phase,
        evidence.push_event_id,
        "reconcile",
        evidence.message_phase == "relay_accepted" && matches!(
            evidence.push_phase.as_str(),
            "relay_accepted" | "rejected" | "not_required" | "terminal_failure" | "expired"
        ),
        with_counters(
            json!({"message": evidence.message}),
            evidence.message_attempts,
            evidence.push_attempts,
            evidence.started_at_ms,
        ),
    )
}

/// Reports account, conversation, migration and push readiness.
fn op_readiness(session: &Session, project: &str, command: &Command) -> std::result::Result<Value, String> {
    readiness_snapshot(session, project, &command.conversation).map(|(body, _)| body)
}

pub(super) fn readiness_snapshot(session: &Session, project: &str, conversation: &ConversationConfig) -> std::result::Result<(Value, Option<ConversationConfig>), String> {
    readiness_with_publications(session, project, conversation, None)
}

pub(super) struct WelcomeEvidence {
    pub operation: String,
    pub accepted: bool,
    pub started_at_ms: u64,
}

impl WelcomeEvidence {
    pub(super) fn admission(&self) -> (&str, bool) {
        (&self.operation, self.accepted)
    }
}

#[derive(Default)]
pub(super) struct ReadinessPublications {
    pub welcomes: BTreeMap<String, WelcomeEvidence>,
    pub key_package_ready: bool,
    pub recovery_package_expires_at: Option<u64>,
}

pub(super) fn readiness_with_publications(session: &Session, project: &str, conversation: &ConversationConfig, publications: Option<&ReadinessPublications>) -> std::result::Result<(Value, Option<ConversationConfig>), String> {
    let binding = session.binding().map_err(|error| error.to_string())?;
    let onboarding_for = |group: &str| match publications {
        Some(publications) => session.onboarding_with_welcome(group,
            publications.welcomes.get(group).map(WelcomeEvidence::admission)),
        None => session.conversation_onboarding_view(group),
    };
    let tokens = if let Some(group) = binding.group_id_hex.clone() {
        session
            .select_push_tokens(&decode_group(Some(group))?)
            .map(|rows| rows.len())
            .unwrap_or(0)
    } else {
        0
    };
    let onboarding = onboarding_for(binding.group_id_hex.as_deref().unwrap_or_default())
        .map_err(|error| error.to_string())?;
    let (profile, devices) = if let Some(group) = binding.group_id_hex.clone() {
        let group = decode_group(Some(group))?;
        let profile = session.conversation_profile(&group).ok().flatten();
        let devices = session.conversation_membership(&group).ok().flatten();
        (profile, devices)
    } else {
        (None, None)
    };
    let pending = binding.migrations.iter().find(|(_, saved)| saved.pending()).map(|(id, saved)| {
        let mut view = migration_view(id, saved);
        if let Ok(target) = decode_group(Some(saved.target_group.clone())) {
            let onboarding = onboarding_for(&saved.target_group).unwrap_or(Value::Null);
            view["canonicalMembership"] = json!(session.conversation_membership(&target).ok().flatten().is_some());
            view["recipientTokenCount"] = json!(session.select_push_tokens(&target).map_or(0, |rows| rows.len()));
            view["testReady"] = json!(migration_target_ready_with_onboarding(session, saved, &target, &onboarding).unwrap_or(false));
            view["onboarding"] = onboarding;
        }
        view
    });
    let (key_package_ready, recovery_package_expires_at) = match publications {
        Some(publications) => (publications.key_package_ready, publications.recovery_package_expires_at),
        None => session.key_package_readiness().map_err(|error| error.to_string())?,
    };
    Ok((json!({
        "ok": true,
        "projectId": project,
        "account": true,
        "pubkey": session.public_key_hex(),
        "groupIdHex": binding.group_id_hex,
        "groupBound": binding.group_id_hex.is_some(),
        "recipient": binding.recipient_hex,
        "recipientEvidence": if let Some(group) = binding.group_id_hex.clone() {
            session.recipient_notification_evidence(&decode_group(Some(group))?).unwrap_or_default()
        } else {
            Vec::<Value>::new()
        },
        "recipientTokenCount": tokens,
        "onboarding": onboarding,
        "canonicalMembership": devices.is_some(),
        "configuredConversationMode": conversation.mode,
        "activeConversationMode": profile.as_ref().map(|config| config.mode),
        "migrationRequired": profile.as_ref().is_some_and(|active| active != conversation),
        "pendingMigration": pending,
        "recipientAccounts": u8::from(devices.is_some()),
        "recipientDevices": devices,
        "keyPackagePublished": key_package_ready,
        "recoveryKeyPackageExpiresAt": recovery_package_expires_at,
        "storageIntegrity": "checked",
        "phoneDelivery": false
    }), profile))
}

/// Stages a push trigger for an injected token. Loopback tests only.
async fn op_stage_push(session: &Session, allow_loopback: bool, command: &Command, operation_id: Option<String>) -> std::result::Result<Value, String> {
    if !allow_loopback {
        return Err("token injection is test-only".into());
    }
    let operation = operation_id.ok_or("operationId is required")?;
    let server = command.server_pubkey_hex.clone().ok_or("serverPubkeyHex is required")?;
    let token = hex::decode(command.encrypted_token_hex.clone().unwrap_or_default())
        .map_err(|_| "encrypted token is not hex".to_owned())?;
    let trigger = notification_gift_wrap(&server, &[token])
        .await
        .map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(&trigger).map_err(|error| error.to_string())?;
    let stored = session.stage_push(&operation, &bytes).map_err(|error| error.to_string())?;
    let publication = session
        .storage()
        .publication(&operation)
        .map_err(|error| error.to_string())?
        .ok_or("publication missing after push staging")?;
    Ok(outcome(
        &operation,
        &publication.message_phase,
        Some(Session::message_id_hex(&publication.message)),
        "prepared",
        None,
        "prepared_push",
        false,
        with_counters(
            json!({"trigger": serde_json::from_slice::<Value>(&stored).unwrap_or(Value::Null)}),
            publication.message_attempts,
            publication.push_attempts,
            publication.started_at_ms,
        ),
    ))
}
