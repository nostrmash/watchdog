//! Native Marmot session.
//!
//! This process embeds the official `marmot-app` runtime (MDK `ca52a04`).
//! It is a separate executable because that runtime links SQLCipher, while the
//! watchdog's operational database links a different SQLite. Cargo allows only
//! one `links = "sqlite3"` package in a binary. Cloudflare does not use this
//! process.
//!
//! MDK local submissions are the send journal. The files under `outbox-boundary`
//! are a projection of that journal plus the direct-conversation id. A pending
//! projection is refreshed from MDK on every retry. It is not a terminal result.
//! `operations.log` is a write-ahead log. Per-alert files keep every operation id.

mod egress;
mod journal;
mod push_trace;
mod relays;

pub use egress::install_egress;

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use cgka_traits::{GroupId, GroupLifecycleState, SendAcceptDisposition};
use marmot_app::{
    AccountSetupRequest, ChatConversationKind, ChatListRow, GroupPushDebugInfo, LocalSendStatus,
    ManagedAccount, MarmotApp, MarmotAppConfig, MarmotAppRuntime, SelfMembership,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use watchdog_core::group_auth::{
    authorize_explicit_roster, authorize_roster_transition, pending_disposition,
    stored_roster_matches, PendingDisposition, TransitionPhase,
};
use watchdog_core::marmot_conversation::{ConversationConfig, MarmotConversationMode};
use watchdog_core::marmot_recovery::{
    active_recipient_tokens, advance_phase, bind_stored_identity, classify_push,
    reconcile_conversation_record, reconcile_send, ConversationLookup, ConversationRecord,
    ConversationStep, IdentityEvidence, IdentityStep, PhaseAttempts, SendStep, StoredSend,
    TokenObservation, UpstreamSend,
};
use zeroize::Zeroizing;

fn public_key_hex(nsec: &str) -> Result<String, String> {
    nostr::prelude::Keys::parse(nsec)
        .map(|keys| keys.public_key().to_hex())
        .map_err(|_| "sender_secret_invalid".to_string())
}

fn transport_evidence(value: &str) -> &'static str {
    match value {
        "token_availability_only" => "token_availability_only",
        "helper_journal" => "helper_journal",
        _ => "not_observed",
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct ConversationMigration {
    account: String,
    recipient: String,
    source: String,
    target: Option<String>,
    config: ConversationConfig,
    phase: MigrationPhase,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum MigrationPhase {
    Pending,
    Committed,
    Cancelled,
}

pub struct Session {
    runtime: MarmotAppRuntime,
    boundary: PathBuf,
    journal: Mutex<journal::Journal>,
    allow_loopback: bool,
    _lock: File,
}

pub fn open(root: &Path, relays: &[String], allow_loopback: bool) -> Result<Session, String> {
    install_egress(allow_loopback)?;
    push_trace::install();
    relays::validate_configured_relays(relays, allow_loopback)?;
    fs::create_dir_all(root).map_err(|error| format!("marmot_root: {error}"))?;
    restrict_dir(root)?;
    let lock_path = root.join("helper.lock");
    let lock = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&lock_path)
        .map_err(|error| format!("marmot_lock: {error}"))?;
    restrict(&lock_path)?;
    if !exclusive_lock(&lock) {
        return Err("helper_already_running".to_string());
    }
    let mut config = MarmotAppConfig::white_noise();
    if allow_loopback {
        let mut deployment = marmot_app::MarmotDeployment::white_noise();
        deployment.discovery_indexer_relays.clear();
        deployment.recovery_operated_relays = relays.to_vec();
        config = config
            .with_deployment(deployment)
            .with_directory_relay_urls(relays.to_vec())
            .with_allow_loopback_relay_endpoints(true);
    }
    let app = MarmotApp::with_relays_and_config(root, relays.to_vec(), config);
    let boundary = root.join("outbox-boundary");
    fs::create_dir_all(&boundary).map_err(|error| format!("marmot_boundary: {error}"))?;
    restrict_dir(&boundary)?;
    fs::create_dir_all(boundary.join("onboard"))
        .map_err(|error| format!("marmot_boundary: {error}"))?;
    restrict_dir(&boundary.join("onboard"))?;
    let operations = journal::Journal::open(&boundary)?;
    Ok(Session {
        runtime: app.runtime(),
        boundary,
        journal: Mutex::new(operations),
        allow_loopback,
        _lock: lock,
    })
}

impl Session {
    pub async fn import_sender(&self, nsec: String, relays: &[String]) -> Result<String, String> {
        relays::validate_configured_relays(relays, self.allow_loopback)?;
        let secret = Zeroizing::new(nsec);
        let endpoints: Vec<cgka_traits::TransportEndpoint> = relays
            .iter()
            .map(|relay| cgka_traits::TransportEndpoint(relay.clone()))
            .collect();
        let request = AccountSetupRequest {
            import_nsec: Some(secret),
            default_relays: endpoints.clone(),
            bootstrap_relays: endpoints.clone(),
            inbox_relays: endpoints,
            publish_missing_relay_lists: true,
            publish_initial_key_package: true,
            ..AccountSetupRequest::default()
        };
        let result = self
            .runtime
            .create_or_import_account(request)
            .await
            .map_err(safe_error)?;
        let account = result.account.account_id_hex;
        self.adopt_account(&account)?;
        Ok(account)
    }

    /// Idempotent onboarding. The same operation id returns the recorded
    /// account and group. It does not mint a second conversation.
    pub async fn onboard(
        &self,
        operation_id: &str,
        nsec: String,
        relays: &[String],
        recipient: &str,
        replace: bool,
    ) -> Result<Value, String> {
        let recipient = account_list(std::slice::from_ref(&recipient.to_string()))?;
        self.onboard_conversation(
            operation_id,
            nsec,
            relays,
            &recipient,
            replace,
            &ConversationConfig::default(),
        )
        .await
    }

    pub async fn onboard_conversation(
        &self,
        operation_id: &str,
        nsec: String,
        relays: &[String],
        recipients: &[String],
        replace: bool,
        config: &ConversationConfig,
    ) -> Result<Value, String> {
        config.validate()?;
        if !operation_token(operation_id) {
            return Err("operation_id_invalid".to_string());
        }
        let recipients = account_list(recipients)?;
        if recipients.len() > 1 && config.mode != MarmotConversationMode::Group {
            return Err("multiple_recipient_accounts_unsupported".into());
        }
        let recipient = recipients[0].clone();
        let expected = public_key_hex(&nsec)?;
        let existing = self.read_onboard(operation_id)?;
        if let Some(record) = existing.as_ref() {
            if record.get("recipient").and_then(Value::as_str) != Some(recipient.as_str())
                || record.get("replace").and_then(Value::as_bool) != Some(replace)
                || !stored_roster_matches(recorded_recipients(record).as_deref(), &recipients)
            {
                return Err("operation_identity_mismatch".to_string());
            }
            if record.get("phase").and_then(Value::as_str) == Some("established") {
                let account = record
                    .get("account")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if account != expected {
                    return Err("operation_identity_mismatch".to_string());
                }
                if !self.account_in_storage(&account) {
                    return Err("mdk_storage_missing".to_string());
                }
                let mut value = record.clone();
                if let Some(object) = value.as_object_mut() {
                    object.insert("reused".to_string(), Value::Bool(true));
                }
                return Ok(value);
            }
            let recorded = record
                .get("conversation")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .map_err(|_| "boundary_corrupt")?
                .unwrap_or_default();
            if config != &recorded {
                return Err("onboarding_conversation_configuration_changed".into());
            }
        }
        let saved_account = existing
            .as_ref()
            .and_then(|value| value.get("account"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let account = if let Some(saved) = saved_account {
            if !saved.eq_ignore_ascii_case(&expected) {
                return Err("operation_identity_mismatch".to_string());
            }
            if !self.account_in_storage(&saved) {
                return Err("mdk_storage_missing".to_string());
            }
            saved
        } else {
            self.write_onboard(&stamp_roster(
                json!({
                    "operation_id": operation_id,
                    "recipient": recipient,
                    "replace": replace,
                    "conversation": config,
                    "phase": "importing"
                }),
                &recipients,
            ))?;
            match self.import_sender(nsec, relays).await {
                Ok(account) => account,
                Err(error)
                    if error.contains("account already exists")
                        && self.account_in_storage(&expected) =>
                {
                    self.adopt_account(&expected)?;
                    expected
                }
                Err(error) => return Err(error),
            }
        };
        self.write_onboard(&stamp_roster(
            json!({
                "operation_id": operation_id,
                "account": account,
                "recipient": recipient,
                "replace": replace,
                "conversation": config,
                "phase": "intending"
            }),
            &recipients,
        ))?;
        let group = if recipients.len() == 1 {
            self.establish_active(&account, &recipient, replace, config)
                .await?
        } else {
            self.establish_explicit_group(&account, &recipients, config)
                .await?
        };
        let value = stamp_roster(
            json!({
                "operation_id": operation_id,
                "account": account,
                "recipient": recipient,
                "group": group,
                "replace": replace,
                "conversation": config,
                "phase": "established",
                "reused": false
            }),
            &recipients,
        );
        self.write_onboard(&value)?;
        Ok(value)
    }

    pub fn onboard_status(&self, operation_id: &str) -> Result<Value, String> {
        if !operation_token(operation_id) {
            return Err("operation_id_invalid".to_string());
        }
        Ok(self
            .read_onboard(operation_id)?
            .unwrap_or_else(|| json!({"operation_id": operation_id, "phase": "absent"})))
    }

    pub async fn identity(
        &self,
        account: &str,
        recipient: &str,
        group: &str,
    ) -> Result<Value, String> {
        let account = account_hex(account)?;
        let recipient = account_hex(recipient)?;
        let evidence = self.evidence(&account, &recipient, group).await?;
        let step = bind_stored_identity(
            Some(&account),
            Some(&account),
            Some(&recipient),
            if group.is_empty() { None } else { Some(group) },
            &recipient,
            false,
            evidence,
        );
        Ok(json!({
            "step": identity_name(step),
            "account_present": evidence.account_in_storage,
            "device_valid": evidence.device_can_sign,
            "storage_matches": evidence.storage_matches,
            "group_available": evidence.group_available,
        }))
    }

    pub async fn readiness(
        &self,
        account: &str,
        recipient: &str,
        group: &str,
    ) -> Result<Value, String> {
        let identity = self.identity(account, recipient, group).await?;
        let account = account_hex(account)?;
        let recipient = account_hex(recipient)?;
        let mut devices = 0_u32;
        let mut tokens = 0_i64;
        if !group.is_empty() {
            if let Ok(members) = self.member_accounts(&account, group).await {
                devices = members
                    .iter()
                    .find(|(id, _)| id == &recipient)
                    .map(|(_, count)| *count)
                    .unwrap_or(0);
            }
            if let Ok(group_id) = group_id(group) {
                if let Ok(count) = self
                    .recipient_token_count(&account, &group_id, &recipient)
                    .await
                {
                    tokens = count;
                }
            }
        }
        let profile = if group.is_empty() {
            None
        } else {
            self.conversation_profile(&account, group)?
                .and_then(row_profile)
        };
        let canonical = identity["group_available"] == true;
        let welcome_accepted = if canonical && profile.is_some() {
            self.group_was_accepted(&account, group)
                .await
                .unwrap_or(false)
        } else {
            false
        };
        Ok(json!({
            "identity": identity,
            "recipient_devices": devices,
            "active_recipient_tokens": tokens,
            "activeConversationMode": profile.as_ref().map(|config| config.mode),
            "activeGroupName": profile.as_ref().map(|config| &config.name),
            "canonicalMembership": canonical,
            "conversationReady": canonical && welcome_accepted && tokens > 0,
            "pendingMigration": self.pending_migration(&account, &recipient)?,
        }))
    }

    pub async fn conversation_readiness(
        &self,
        account: &str,
        recipient: &str,
        group: &str,
        config: &ConversationConfig,
    ) -> Result<Value, String> {
        let account = account_hex(account)?;
        let recipient = account_hex(recipient)?;
        let group = self
            .active_conversation(&account, &recipient, group)
            .unwrap_or_default();
        let readiness = self.readiness(&account, &recipient, &group).await?;
        let profile = if group.is_empty() {
            None
        } else {
            self.conversation_profile(&account, &group)?
                .and_then(row_profile)
        };
        Ok(json!({
            "configuredConversationMode": config.mode,
            "activeConversationMode": readiness["activeConversationMode"],
            "canonicalMembership": readiness["canonicalMembership"],
            "conversationReady": readiness["conversationReady"],
            "migrationRequired": profile.as_ref().is_some_and(|current| current != config),
            "conversationId": if group.is_empty() { None } else { Some(group) },
            "conversationEstablishmentPending": matches!(self.conversation_state(&conversation_key(&account, &recipient))?, ConversationState::Intending { .. }),
            "pendingMigration": readiness["pendingMigration"],
            "recipientAccounts": u8::from(readiness["canonicalMembership"] == true),
            "recipientDevices": readiness["recipient_devices"],
            "activeRecipientTokens": readiness["active_recipient_tokens"],
        }))
    }

    pub async fn create_group(
        &self,
        account: &str,
        _name: &str,
        members: &[String],
    ) -> Result<String, String> {
        self.create_conversation(account, members, &ConversationConfig::default())
            .await
    }

    pub async fn create_conversation(
        &self,
        account: &str,
        members: &[String],
        config: &ConversationConfig,
    ) -> Result<String, String> {
        let account = account_hex(account)?;
        config.validate()?;
        if members.len() != 1 {
            return self
                .establish_explicit_group(&account, members, config)
                .await;
        }
        let peer = only_recipient(members)?;
        self.establish_active(&account, &peer, false, config).await
    }

    async fn establish_explicit_group(
        &self,
        account: &str,
        members: &[String],
        config: &ConversationConfig,
    ) -> Result<String, String> {
        if config.mode != MarmotConversationMode::Group {
            return Err("multiple_recipient_accounts_unsupported".into());
        }
        let peers = account_list(members)?;
        if peers.len() < 2 {
            return Err("exactly_one_recipient_account_required".into());
        }
        if peers.iter().any(|peer| peer == account) {
            return Err("distinct_recipient_required".into());
        }
        let key = explicit_group_key(account, &peers);
        if let ConversationState::Established(saved) = self.conversation_state(&key)? {
            self.authorize_roster(account, &saved, &peers).await?;
            return Ok(saved);
        }
        let refs = peers.iter().map(String::as_str).collect::<Vec<_>>();
        let rows = self.runtime.chat_list(account, true).map_err(safe_error)?;
        for row in rows {
            if row.group_name != config.name
                || row.conversation_kind != ChatConversationKind::Group
                || row.lifecycle_state == GroupLifecycleState::Disbanded
                || row.disbanding
                || row.leave_requested_at_ms.is_some()
                || row.self_membership != SelfMembership::Member
                || row.pending_confirmation
            {
                continue;
            }
            let observed = self.member_ids(account, &row.group_id_hex).await?;
            if authorize_explicit_roster(&observed, account, &refs).is_ok() {
                self.remember_explicit_group(&key, &row.group_id_hex, &peers, None)?;
                return Ok(row.group_id_hex);
            }
        }
        self.mark_intending(&key)?;
        let created = self
            .runtime
            .create_group_detailed(account, &config.name, &peers, None)
            .await
            .map_err(safe_error)?;
        let group = created
            .operation
            .ok_or_else(|| "no_eligible_member".to_string())?;
        let id = group.group_id.to_string();
        self.remember_explicit_group(&key, &id, &peers, None)?;
        Ok(id)
    }

    pub async fn reonboard(&self, account: &str, members: &[String]) -> Result<String, String> {
        let account = account_hex(account)?;
        let peer = only_recipient(members)?;
        self.establish_active(&account, &peer, true, &ConversationConfig::default())
            .await
    }

    async fn establish_active(
        &self,
        account: &str,
        peer: &str,
        replace: bool,
        config: &ConversationConfig,
    ) -> Result<String, String> {
        let key = conversation_key(account, peer);
        if let ConversationState::Established(saved) = self.conversation_state(&key)? {
            if let Some(actual) = self
                .conversation_profile(account, &saved)?
                .and_then(row_profile)
            {
                if actual != *config {
                    self.authorize_send(account, &saved, peer).await?;
                    return Ok(saved);
                }
            }
        }
        self.establish_conversation(account, peer, &key, config, replace)
            .await
    }

    async fn establish_conversation(
        &self,
        account: &str,
        peer: &str,
        key: &str,
        config: &ConversationConfig,
        replace: bool,
    ) -> Result<String, String> {
        if account == peer {
            return Err("distinct_recipient_required".into());
        }
        let saved = self.conversation_state(key)?;
        let (lookup, existing_id) = match config.mode {
            MarmotConversationMode::Direct => self.lookup_direct(account, peer).await?,
            MarmotConversationMode::Group => self.lookup_named(account, peer, &config.name).await?,
        };
        if let ConversationState::Established(saved_id) = &saved {
            if let Some(found) = existing_id {
                if found.eq_ignore_ascii_case(saved_id) {
                    return Ok(saved_id.clone());
                }
                if replace {
                    self.remember_group(key, &found)?;
                    return Ok(found);
                }
                return Err("conversation_mismatch".into());
            }
            if lookup == ConversationLookup::NotReusable {
                return Err("conversation_not_reusable".into());
            }
            // Existing bindings can outlive a temporarily unavailable index.
            // A new send still checks live MDK membership before submission.
            return Ok(saved_id.clone());
        }
        let now = unix_ms();
        let record = match &saved {
            ConversationState::Absent => ConversationRecord::Absent,
            ConversationState::Intending {
                empty_lookups,
                started_at_ms,
            } => ConversationRecord::Intending {
                empty_lookups: *empty_lookups,
                age_ms: now.saturating_sub(*started_at_ms),
            },
            ConversationState::Established(_) => ConversationRecord::Established,
        };
        match reconcile_conversation_record(record, lookup) {
            ConversationStep::UseSaved => Err("marmot_group_missing".to_string()),
            ConversationStep::RetryIndex => {
                if matches!(lookup, ConversationLookup::None) {
                    self.note_empty_lookup(key)?;
                }
                Err("conversation_index_not_ready".to_string())
            }
            ConversationStep::NotReusable => Err("conversation_not_reusable".to_string()),
            ConversationStep::UseExisting => {
                let id = existing_id.ok_or_else(|| "marmot_group_missing".to_string())?;
                self.remember_group(key, &id)?;
                Ok(id)
            }
            ConversationStep::Create => {
                self.mark_intending(key)?;
                let members = vec![peer.to_string()];
                let created = self
                    .runtime
                    .create_group_detailed(account, &config.name, &members, None)
                    .await
                    .map_err(safe_error)?;
                let group = created
                    .operation
                    .ok_or_else(|| "no_eligible_member".to_string())?;
                let id = group.group_id.to_string();
                self.remember_group(key, &id)?;
                Ok(id)
            }
        }
    }

    async fn lookup_direct(
        &self,
        account: &str,
        peer: &str,
    ) -> Result<(ConversationLookup, Option<String>), String> {
        match self
            .runtime
            .existing_direct_conversation(account, peer)
            .await
        {
            Ok(Some(existing)) if existing.reusable => {
                Ok((ConversationLookup::Reusable, Some(existing.group_id_hex)))
            }
            Ok(Some(_)) => Ok((ConversationLookup::NotReusable, None)),
            Ok(None) => Ok((ConversationLookup::None, None)),
            Err(error) => {
                let text = safe_error(error);
                if text.contains("direct_conversation_index_not_ready")
                    || text.contains("IndexNotReady")
                    || text.contains("not ready")
                {
                    Ok((ConversationLookup::NotReady, None))
                } else {
                    Err(text)
                }
            }
        }
    }

    async fn lookup_named(
        &self,
        account: &str,
        peer: &str,
        name: &str,
    ) -> Result<(ConversationLookup, Option<String>), String> {
        let rows = self.runtime.chat_list(account, true).map_err(safe_error)?;
        let mut candidates = Vec::new();
        let mut awaiting_projection = false;
        for row in rows {
            if row.group_name != name
                || row.conversation_kind != ChatConversationKind::Group
                || row.lifecycle_state == GroupLifecycleState::Disbanded
                || row.disbanding
                || row.leave_requested_at_ms.is_some()
                || row.self_membership != SelfMembership::Member
            {
                continue;
            }
            if row.pending_confirmation {
                awaiting_projection = true;
                continue;
            }
            let members = self.member_ids(account, &row.group_id_hex).await?;
            if authorize_explicit_roster(&members, account, &[peer]).is_ok() {
                candidates.push((row.activity_sort_at, row.group_id_hex));
            }
        }
        candidates.sort_unstable();
        if let Some((_, group)) = candidates.pop() {
            Ok((ConversationLookup::Reusable, Some(group)))
        } else if awaiting_projection {
            Ok((ConversationLookup::NotReady, None))
        } else {
            Ok((ConversationLookup::None, None))
        }
    }

    fn conversation_profile(
        &self,
        account: &str,
        group: &str,
    ) -> Result<Option<ChatListRow>, String> {
        self.runtime
            .chat_list_row(account, group)
            .map_err(safe_error)
    }

    pub async fn migrate(
        &self,
        action: &str,
        project: &str,
        id: &str,
        account: &str,
        recipient: &str,
        fallback_group: &str,
        config: &ConversationConfig,
    ) -> Result<Value, String> {
        if !operation_token(project) || !operation_token(id) {
            return Err("migration_operation_id_invalid".into());
        }
        let account = account_hex(account)?;
        let recipient = account_hex(recipient)?;
        config.validate()?;
        let active_key = conversation_key(&account, &recipient);
        let key = format!("migration:{project}:{id}");
        let mut saved = self.read_migration(&key)?;
        if let Some(record) = &saved {
            if record.account != account || record.recipient != recipient {
                return Err("operation_identity_mismatch".into());
            }
            if record.phase != MigrationPhase::Pending {
                let mut view = migration_view(id, record);
                view["activeConversationId"] =
                    json!(self.active_conversation(&account, &recipient, fallback_group)?);
                return Ok(view);
            }
        }
        if action == "cancel" {
            let mut record = saved.ok_or("migration_not_prepared")?;
            record.phase = MigrationPhase::Cancelled;
            self.write_migration(&key, &record, None)?;
            return Ok(migration_view(id, &record));
        }
        let source = self.active_conversation(&account, &recipient, fallback_group)?;
        if saved.is_none() && action == "prepare" {
            if self.pending_migration(&account, &recipient)?.is_some() {
                return Err("another_migration_is_pending".into());
            }
            let actual = self
                .conversation_profile(&account, &source)?
                .and_then(row_profile)
                .ok_or("conversation_projection_unavailable")?;
            if actual == *config {
                return Err("active_conversation_matches_configuration".into());
            }
            let record = ConversationMigration {
                account: account.clone(),
                recipient: recipient.clone(),
                source: source.clone(),
                target: None,
                config: config.clone(),
                phase: MigrationPhase::Pending,
            };
            self.write_migration(&key, &record, None)?;
            saved = Some(record);
        }
        let mut record = saved.ok_or("migration_not_prepared")?;
        if record.config != *config || record.source != source {
            return Err("migration_configuration_changed".into());
        }
        if action == "prepare" && record.target.is_none() {
            let slot = format!("candidate:{key}");
            let target = self
                .establish_conversation(&account, &recipient, &slot, config, false)
                .await?;
            if target == source {
                return Err("migration_conversation_mismatch".into());
            }
            record.target = Some(target);
            self.write_migration(&key, &record, None)?;
        }
        let target = record.target.clone().ok_or("migration_not_prepared")?;
        let mut view = migration_view(id, &record);
        if matches!(action, "test" | "commit") {
            self.sync().await?;
        }
        let readiness = self.readiness(&account, &recipient, &target).await?;
        view["targetReadiness"] = readiness.clone();
        if action == "prepare" {
            return Ok(view);
        }
        let target_ready = readiness["conversationReady"] == true
            && readiness["active_recipient_tokens"]
                .as_i64()
                .is_some_and(|count| count > 0)
            && self
                .conversation_profile(&account, &target)?
                .and_then(row_profile)
                .as_ref()
                == Some(config);
        if !target_ready {
            view["blockedBy"] = json!("migration_target_not_ready");
            return Ok(view);
        }
        let test_id = format!(
            "migration-test:{}",
            payload_hash(&format!("{project}:{id}"))
        );
        if action == "test" {
            let text = format!("Watchdog {project} conversation migration test ({id}).");
            view["test"] = self
                .send_in_project(&test_id, project, &account, &target, &text, &[recipient])
                .await?;
            return Ok(view);
        }
        if action != "commit" {
            return Err("invalid_migration_action".into());
        }
        if !self.read_binding(&test_id)?.is_some_and(|test| {
            test["group"] == target && test["message_state"] == "relay_accepted"
        }) {
            view["blockedBy"] = json!("migration_test_pending");
            return Ok(view);
        }
        if self.journal()?.group_has_pending_sends(&source) {
            view["blockedBy"] = json!("source_operations_pending");
            return Ok(view);
        }
        record.phase = MigrationPhase::Committed;
        self.write_migration(&key, &record, Some(&active_key))?;
        let mut view = migration_view(id, &record);
        view["activeConversationId"] = json!(target);
        Ok(view)
    }

    fn active_conversation(
        &self,
        account: &str,
        recipient: &str,
        fallback: &str,
    ) -> Result<String, String> {
        if let ConversationState::Established(group) =
            self.conversation_state(&conversation_key(account, recipient))?
        {
            Ok(group)
        } else {
            normalize_group(fallback)
        }
    }

    pub async fn deliver(
        &self,
        alert: &str,
        project: &str,
        account: &str,
        fallback_group: &str,
        text: &str,
        allow: &[String],
    ) -> Result<Value, String> {
        if alert.starts_with("migration-test:") {
            return Err("alert_id_reserved_for_migration".into());
        }
        if alert.starts_with("roster-test:") {
            return Err("alert_id_reserved_for_roster_transition".into());
        }
        let account = account_hex(account)?;
        let recipients = account_list(allow)?;
        let recipient = recipients[0].clone();
        let group = match self.read_binding(alert)? {
            Some(row) if row["disposition"] != "released" => row["group"]
                .as_str()
                .ok_or("alert_identity_mismatch")?
                .to_owned(),
            _ if self.started(alert)? => normalize_group(fallback_group)?,
            _ if recipients.len() == 1 => {
                self.active_conversation(&account, &recipient, fallback_group)?
            }
            _ => self.active_explicit(&account, &recipients, fallback_group)?,
        };
        self.send_in_project(alert, project, &account, &group, text, &recipients)
            .await
    }

    fn active_explicit(
        &self,
        account: &str,
        recipients: &[String],
        fallback: &str,
    ) -> Result<String, String> {
        if let ConversationState::Established(group) =
            self.conversation_state(&explicit_group_key(account, recipients))?
        {
            Ok(group)
        } else {
            normalize_group(fallback)
        }
    }

    fn read_migration(&self, key: &str) -> Result<Option<ConversationMigration>, String> {
        self.conversations()?
            .get(key)
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| "boundary_corrupt".into())
    }

    fn pending_migration(&self, account: &str, recipient: &str) -> Result<Option<Value>, String> {
        let conversations = self.conversations()?;
        let records = conversations.as_object().ok_or("boundary_corrupt")?;
        for (key, value) in records {
            if !key.starts_with("migration:") {
                continue;
            }
            let record: ConversationMigration =
                serde_json::from_value(value.clone()).map_err(|_| "boundary_corrupt")?;
            if record.account == account
                && record.recipient == recipient
                && record.phase == MigrationPhase::Pending
            {
                let (_, id) = key["migration:".len()..]
                    .split_once(':')
                    .ok_or("boundary_corrupt")?;
                return Ok(Some(migration_view(id, &record)));
            }
        }
        Ok(None)
    }

    fn write_migration(
        &self,
        key: &str,
        record: &ConversationMigration,
        active_key: Option<&str>,
    ) -> Result<(), String> {
        let mut document = self.conversations()?;
        let records = document.as_object_mut().ok_or("boundary_corrupt")?;
        records.insert(key.to_owned(), json!(record));
        if let Some(active_key) = active_key {
            records.insert(
                active_key.to_owned(),
                json!({"group_id": record.target, "phase": "established"}),
            );
        }
        journal::atomic_json(&self.conversation_path(), &document)
    }

    pub async fn member_ids(&self, account: &str, group_hex: &str) -> Result<Vec<String>, String> {
        Ok(self
            .member_accounts(account, group_hex)
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .collect())
    }

    async fn member_accounts(
        &self,
        account: &str,
        group_hex: &str,
    ) -> Result<Vec<(String, u32)>, String> {
        let group = group_id(group_hex)?;
        let members = self
            .runtime
            .group_members(account, &group)
            .await
            .map_err(safe_error)?;
        Ok(members
            .into_iter()
            .map(|member| {
                (
                    member.member_id_hex.to_ascii_lowercase(),
                    member.device_count,
                )
            })
            .collect())
    }

    pub async fn send_once(
        &self,
        alert_id: &str,
        account: &str,
        group_hex: &str,
        text: &str,
        allow: &[String],
    ) -> Result<Value, String> {
        self.send_in_project(alert_id, "", account, group_hex, text, allow)
            .await
    }

    /// Opens a new explicit conversation for `roster`. The source group stays
    /// the active binding until `commit`. Removing an account does not revoke
    /// a message that account already decrypted.
    pub async fn roster(
        &self,
        action: &str,
        operation_id: &str,
        account: &str,
        source_group: &str,
        name: &str,
        roster: &[String],
    ) -> Result<Value, String> {
        if !transition_id_ok(operation_id) {
            return Err("roster_transition_id_invalid".into());
        }
        let account = account_hex(account)?;
        match action {
            "prepare" => {
                self.prepare_roster(&account, operation_id, source_group, name, roster)
                    .await
            }
            "commit" => self.commit_roster(&account, operation_id).await,
            "cancel" => self.cancel_roster(&account, operation_id).await,
            _ => Err("invalid_roster_action".into()),
        }
    }

    async fn prepare_roster(
        &self,
        account: &str,
        operation_id: &str,
        source_group: &str,
        name: &str,
        roster: &[String],
    ) -> Result<Value, String> {
        let source_group = normalize_group(source_group)?;
        let target_roster = account_list(roster)?;
        if let Some(existing) = self.read_roster(account, operation_id)? {
            if existing["phase"] == "cancelled" {
                return Err("roster_transition_cancelled".into());
            }
            let saved = string_list(&existing["target_roster"]);
            if !stored_roster_matches(Some(&saved), &target_roster) {
                return Err("operation_identity_mismatch".into());
            }
            if existing["phase"] == "committed"
                || existing["target"].as_str().is_some_and(|id| !id.is_empty())
            {
                return Ok(roster_view(operation_id, &existing));
            }
        }
        let profile = self
            .conversation_profile(account, &source_group)?
            .ok_or("conversation_projection_unavailable")?;
        let direct = profile.conversation_kind == ChatConversationKind::Direct
            || (profile.group_name.trim().is_empty()
                && self.member_ids(account, &source_group).await?.len() == 2);
        let source_roster = self.source_roster(account, &source_group)?;
        let (_, canonical) =
            authorize_roster_transition(direct, account, &source_roster, &target_roster)
                .map_err(|error| error.to_string())?;
        let generation_before = self
            .generation_of_group(account, &source_group)?
            .unwrap_or(1);
        let mut record = json!({
            "account": account,
            "source": source_group,
            "target": "",
            "source_roster": source_roster,
            "target_roster": canonical,
            "generation_before": generation_before,
            "generation_after": generation_before.saturating_add(1),
            "phase": "pending",
            "name": name,
        });
        self.write_roster(account, operation_id, &record)?;
        self.withhold_unencrypted(account, &source_group).await?;
        let created = match self
            .runtime
            .create_group_detailed(account, name, &canonical, None)
            .await
        {
            Ok(created) => created,
            Err(error) => {
                record["phase"] = json!("cancelled");
                self.write_roster(account, operation_id, &record)?;
                return Err(safe_error(error));
            }
        };
        let group = created
            .operation
            .ok_or_else(|| "no_eligible_member".to_string())?;
        let target = group.group_id.to_string();
        if target.eq_ignore_ascii_case(&source_group) {
            record["phase"] = json!("cancelled");
            self.write_roster(account, operation_id, &record)?;
            return Err("roster_transition_reused_source".into());
        }
        record["target"] = json!(target);
        self.write_roster(account, operation_id, &record)?;
        let mut view = roster_view(operation_id, &record);
        view["removalRevokesDecryptedMessages"] = json!(false);
        Ok(view)
    }

    async fn commit_roster(&self, account: &str, operation_id: &str) -> Result<Value, String> {
        let Some(mut record) = self.read_roster(account, operation_id)? else {
            return Err("roster_transition_absent".into());
        };
        if record["phase"] == "committed" {
            return Ok(roster_view(operation_id, &record));
        }
        if record["phase"] != "pending" {
            return Err("roster_transition_absent".into());
        }
        let target = record["target"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("roster_transition_absent")?
            .to_string();
        let roster = string_list(&record["target_roster"]);
        let devices = self.device_rows(account, &target, &roster).await?;
        if roster
            .iter()
            .any(|id| !devices.iter().any(|row| row.starts_with(&format!("{id}:"))))
        {
            return Err("recipient_device_absent".into());
        }
        let test_id = format!("roster-test:{operation_id}");
        let group = group_id(&target)?;
        let admitted = self
            .runtime
            .local_send_status(account, &group, &test_id)
            .map_err(safe_error)?
            .is_some();
        let stored = self.read_binding(&test_id)?;
        let stored_ok = stored.as_ref().is_some_and(|row| {
            row["group"].as_str() == Some(target.as_str())
                && stored_roster_matches(recorded_recipients(row).as_deref(), &roster)
        });
        if !admitted || !stored_ok {
            return Err("roster_test_pending".into());
        }
        record["phase"] = json!("committed");
        record["device_authorization"] = json!(devices);
        self.write_roster(account, operation_id, &record)?;
        let generation = record["generation_after"].as_u64();
        // A named group that shrinks to one account stays on the group key.
        // The direct-conversation key is a different binding.
        let key = explicit_group_key(account, &roster);
        self.remember_explicit_group(&key, &target, &roster, generation)?;
        let mut view = roster_view(operation_id, &record);
        view["removalRevokesDecryptedMessages"] = json!(false);
        Ok(view)
    }

    async fn cancel_roster(&self, account: &str, operation_id: &str) -> Result<Value, String> {
        let Some(mut record) = self.read_roster(account, operation_id)? else {
            return Err("roster_transition_absent".into());
        };
        if record["phase"] == "committed" {
            return Err("roster_transition_committed".into());
        }
        record["phase"] = json!("cancelled");
        self.write_roster(account, operation_id, &record)?;
        let source = record["source"].as_str().unwrap_or("").to_string();
        let pending = self.journal()?.submitting_for_group(&source);
        for (id, mut value) in pending {
            if value.get("withheld").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let group = group_id(&source)?;
            if self
                .runtime
                .local_send_status(account, &group, &id)
                .map_err(safe_error)?
                .is_some()
            {
                continue;
            }
            if let Some(object) = value.as_object_mut() {
                object.insert("withheld".to_string(), json!(false));
            }
            self.write_record(&id, &value)?;
        }
        Ok(roster_view(operation_id, &record))
    }

    fn membership_disposition(
        &self,
        account: &str,
        group_hex: &str,
        recipients: &[String],
        recorded: bool,
    ) -> Result<PendingDisposition, String> {
        let records = self.roster_records(account)?;
        let pending = records.iter().any(|row| row["phase"] == "pending");
        let committed = records.iter().any(|row| row["phase"] == "committed");
        let phase = if pending {
            TransitionPhase::Pending
        } else if committed {
            TransitionPhase::Committed
        } else {
            return Ok(PendingDisposition::Admit);
        };
        let on_source = records.iter().any(|row| {
            (row["phase"] == "pending" || row["phase"] == "committed")
                && row["source"]
                    .as_str()
                    .is_some_and(|source| source.eq_ignore_ascii_case(group_hex))
        });
        let group_key = explicit_group_key(account, recipients);
        let on_group = matches!(
            self.conversation_state(&group_key)?,
            ConversationState::Established(saved) if saved.eq_ignore_ascii_case(group_hex)
        );
        let on_direct = if recipients.len() == 1 {
            matches!(
                self.conversation_state(&conversation_key(account, &recipients[0]))?,
                ConversationState::Established(saved) if saved.eq_ignore_ascii_case(group_hex)
            )
        } else {
            false
        };
        let on_active = on_group || on_direct;
        Ok(pending_disposition(
            false, recorded, on_source, on_active, phase,
        ))
    }

    fn membership_refusal(&self, account: &str) -> String {
        let committed = self.roster_records(account).ok().is_some_and(|records| {
            records.iter().any(|row| row["phase"] == "committed")
                && records.iter().all(|row| row["phase"] != "pending")
        });
        if committed {
            "new alert is not published to a removed account".into()
        } else {
            "a roster transition is pending for this conversation".into()
        }
    }

    fn roster_test_matches(
        &self,
        alert_id: &str,
        account: &str,
        group_hex: &str,
        recipients: &[String],
    ) -> Result<bool, String> {
        let Some(operation_id) = alert_id.strip_prefix("roster-test:") else {
            return Ok(false);
        };
        let Some(record) = self.read_roster(account, operation_id)? else {
            return Err("roster_transition_absent".into());
        };
        if record["phase"] != "pending" {
            return Err("roster_transition_absent".into());
        }
        if record["target"].as_str() != Some(group_hex) {
            return Err("roster_transition_absent".into());
        }
        let target = string_list(&record["target_roster"]);
        if !stored_roster_matches(Some(&target), recipients) {
            return Err("operation_identity_mismatch".into());
        }
        Ok(true)
    }

    async fn withhold_unencrypted(&self, account: &str, group_hex: &str) -> Result<(), String> {
        let pending = self.journal()?.submitting_for_group(group_hex);
        let group = group_id(group_hex)?;
        for (id, mut value) in pending {
            if self
                .runtime
                .local_send_status(account, &group, &id)
                .map_err(safe_error)?
                .is_some()
            {
                continue;
            }
            if let Some(object) = value.as_object_mut() {
                object.insert("withheld".to_string(), json!(true));
                object.insert(
                    "status_detail".to_string(),
                    json!("membership_generation_held"),
                );
            }
            self.write_record(&id, &value)?;
        }
        Ok(())
    }

    async fn stamp_membership(
        &self,
        value: &mut Value,
        account: &str,
        group_hex: &str,
        recipients: &[String],
    ) -> Result<(), String> {
        let Some(object) = value.as_object_mut() else {
            return Ok(());
        };
        if let Some(generation) = self.generation_of_group(account, group_hex)? {
            object.insert("membership_generation".to_string(), json!(generation));
        }
        let devices = self.device_rows(account, group_hex, recipients).await?;
        if !devices.is_empty() {
            object.insert("device_authorization".to_string(), json!(devices));
        }
        Ok(())
    }

    async fn device_rows(
        &self,
        account: &str,
        group_hex: &str,
        recipients: &[String],
    ) -> Result<Vec<String>, String> {
        let members = self.member_accounts(account, group_hex).await?;
        let mut rows = Vec::new();
        for (id, devices) in members {
            if devices == 0 || !recipients.iter().any(|recipient| recipient == &id) {
                continue;
            }
            rows.push(format!("{id}:{devices}"));
        }
        rows.sort();
        Ok(rows)
    }

    fn generation_of_group(&self, account: &str, group_hex: &str) -> Result<Option<u64>, String> {
        let document = self.conversations()?;
        let Some(records) = document.as_object() else {
            return Ok(None);
        };
        for (key, value) in records {
            if !key.starts_with(&format!("{account}:")) || key.contains("roster:") {
                continue;
            }
            if value.get("group_id").and_then(Value::as_str) == Some(group_hex) {
                return Ok(value.get("membership_generation").and_then(Value::as_u64));
            }
        }
        Ok(None)
    }

    fn source_roster(&self, account: &str, group_hex: &str) -> Result<Vec<String>, String> {
        let document = self.conversations()?;
        let records = document.as_object().ok_or("boundary_corrupt")?;
        for (key, value) in records {
            if !key.starts_with(&format!("{account}:")) {
                continue;
            }
            if value.get("group_id").and_then(Value::as_str) != Some(group_hex) {
                continue;
            }
            if let Some(roster) = recorded_recipients(value) {
                return Ok(roster);
            }
            if let Some((_, peer)) = key.split_once(':') {
                if peer.len() == 64 && peer.chars().all(|ch| ch.is_ascii_hexdigit()) {
                    return Ok(vec![peer.to_string()]);
                }
            }
        }
        Err("conversation_unavailable".into())
    }

    fn roster_records(&self, account: &str) -> Result<Vec<Value>, String> {
        let document = self.conversations()?;
        let records = document.as_object().ok_or("boundary_corrupt")?;
        let prefix = format!("roster:{account}:");
        Ok(records
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .map(|(_, value)| value.clone())
            .collect())
    }

    fn read_roster(&self, account: &str, operation_id: &str) -> Result<Option<Value>, String> {
        Ok(self
            .conversations()?
            .get(&roster_key(account, operation_id))
            .cloned())
    }

    fn write_roster(
        &self,
        account: &str,
        operation_id: &str,
        record: &Value,
    ) -> Result<(), String> {
        let mut document = self.conversations()?;
        let records = document.as_object_mut().ok_or("boundary_corrupt")?;
        records.insert(roster_key(account, operation_id), record.clone());
        journal::atomic_json(&self.conversation_path(), &document)
    }

    pub async fn send_in_project(
        &self,
        alert_id: &str,
        project: &str,
        account: &str,
        group_hex: &str,
        text: &str,
        allow: &[String],
    ) -> Result<Value, String> {
        if !operation_token(alert_id) {
            return Err("alert_id_invalid".to_string());
        }
        let account = account_hex(account)?;
        let group_hex = normalize_group(group_hex)?;
        let group = group_id(&group_hex)?;
        let recipients = account_list(allow)?;
        let recipient = recipients[0].clone();
        let payload = payload_hash(text);
        let binding = self.read_binding(alert_id)?;
        if let Some(value) = binding.as_ref() {
            if !journal_identity_matches(
                value,
                project,
                &account,
                &recipients,
                &group_hex,
                &payload,
            ) {
                return Err("alert_identity_mismatch".to_string());
            }
        }
        let stored = binding
            .filter(|value| value.get("disposition").and_then(Value::as_str) != Some("released"));
        let legacy_started = stored.is_none() && self.started(alert_id)?;
        let stored_phase = stored
            .as_ref()
            .and_then(stored_phase)
            .or(legacy_started.then_some(StoredSend::Submitting));
        let prior = stored.as_ref().map(read_attempts).unwrap_or_default();
        let refresh = !matches!(
            stored_phase,
            None | Some(StoredSend::Published | StoredSend::Rejected)
        );
        if refresh {
            let _ = self.runtime.catch_up_accounts().await;
        }
        let status = self
            .runtime
            .local_send_status(&account, &group, alert_id)
            .map_err(safe_error)?;
        if status.is_none() {
            if stored
                .as_ref()
                .is_some_and(|row| row.get("withheld").and_then(Value::as_bool) == Some(true))
            {
                return Err("membership_generation_held".to_string());
            }
            let qualification =
                self.roster_test_matches(alert_id, &account, &group_hex, &recipients)?;
            if !qualification {
                match self.membership_disposition(
                    &account,
                    &group_hex,
                    &recipients,
                    stored.is_some(),
                )? {
                    PendingDisposition::Admit | PendingDisposition::Replay => {}
                    PendingDisposition::Withhold => {
                        if let Some(row) = stored.clone() {
                            let mut held = row;
                            if let Some(object) = held.as_object_mut() {
                                object.insert("withheld".to_string(), json!(true));
                                object.insert(
                                    "status_detail".to_string(),
                                    json!("membership_generation_held"),
                                );
                            }
                            self.write_record(alert_id, &held)?;
                        }
                        return Err("membership_generation_held".to_string());
                    }
                    PendingDisposition::Refuse => {
                        return Err(self.membership_refusal(&account));
                    }
                }
            }
        }
        match reconcile_send(stored_phase, true, upstream_of(status.as_ref())) {
            SendStep::IdentityMismatch => Err("alert_identity_mismatch".to_string()),
            SendStep::ProjectUpstream => {
                let status = status.ok_or_else(|| "completion_unknown".to_string())?;
                let value = self
                    .project_status(
                        alert_id,
                        project,
                        &account,
                        &group,
                        &recipient,
                        &payload,
                        status,
                        prior,
                        stored.as_ref(),
                    )
                    .await?;
                self.write_record(alert_id, &value)?;
                Ok(value)
            }
            SendStep::KeepStoredTerminal => {
                let stored = stored.ok_or_else(|| "completion_unknown".to_string())?;
                let value = self.finish_record(stored, prior)?;
                self.write_record(alert_id, &value)?;
                Ok(value)
            }
            SendStep::CompletionUnknown => self.mark_unknown(
                alert_id,
                project,
                &account,
                &recipient,
                &group_hex,
                &payload,
                prior,
                "completion_unknown",
            ),
            SendStep::Submit => {
                if stored_phase.is_some() {
                    return Err("operation_already_recorded".to_string());
                }
                self.authorize_roster(&account, &group_hex, &recipients)
                    .await?;
                let mut intent = stamp_roster(
                    json!({
                        "operation_id": alert_id,
                        "project": project,
                        "account": account,
                        "recipient": recipient,
                        "group": group_hex,
                        "operation_type": "application_message",
                        "payload_sha256": payload,
                        "disposition": "submitting",
                        "message_phase": "prepared",
                        "message_state": "prepared",
                        "published": 0,
                        "message_ids": [],
                        "message_event_id": Value::Null,
                        "push": "unknown",
                        "push_state": "unknown",
                        "push_event_id": Value::Null,
                        "push_evidence": "intent_recorded",
                        "push_error": Value::Null,
                        "push_attempts": Value::Null,
                        "hold": true,
                        "preserve_message": true,
                        "terminal": false
                    }),
                    &recipients,
                );
                self.stamp_membership(&mut intent, &account, &group_hex, &recipients)
                    .await?;
                self.write_record(alert_id, &intent)?;
                crash_after("intent")?;
                if let Err(error) = self
                    .runtime
                    .submit_text(&account, &group, text.to_string(), alert_id.to_string())
                    .await
                {
                    return self
                        .recover_submit_error(
                            alert_id, project, &account, &group, &recipient, &group_hex, &payload,
                            prior, &intent, error,
                        )
                        .await;
                }
                crash_after("submitted")?;
                let status = match self.runtime.local_send_status(&account, &group, alert_id) {
                    Ok(Some(status)) => status,
                    Ok(None) | Err(_) => {
                        return self.mark_unknown(
                            alert_id,
                            project,
                            &account,
                            &recipient,
                            &group_hex,
                            &payload,
                            prior,
                            "status_not_visible",
                        );
                    }
                };
                crash_after("pending")?;
                let value = self
                    .project_status(
                        alert_id,
                        project,
                        &account,
                        &group,
                        &recipient,
                        &payload,
                        status,
                        prior,
                        Some(&intent),
                    )
                    .await?;
                crash_after("accepted")?;
                self.write_record(alert_id, &value)?;
                crash_after("persisted")?;
                crash_after("push")?;
                Ok(value)
            }
        }
    }

    async fn authorize_send(
        &self,
        account: &str,
        group_hex: &str,
        recipient: &str,
    ) -> Result<(), String> {
        self.authorize_roster(account, group_hex, &[recipient.to_string()])
            .await
    }

    async fn authorize_roster(
        &self,
        account: &str,
        group_hex: &str,
        recipients: &[String],
    ) -> Result<(), String> {
        let members = self.member_accounts(account, group_hex).await?;
        let ids: Vec<String> = members
            .into_iter()
            .filter(|(_, devices)| *devices > 0)
            .map(|(id, _)| id)
            .collect();
        // This read is not held across submit_text. MDK has no API that admits
        // the kind-9 message and the current member set in one transaction.
        // A failed or unusable roster refuses the send. A roster that passes
        // can still change before the worker encrypts.
        let refs = recipients.iter().map(String::as_str).collect::<Vec<_>>();
        authorize_explicit_roster(&ids, account, &refs)?;
        let row = self
            .conversation_profile(account, group_hex)?
            .ok_or("conversation_projection_unavailable")?;
        if row.disbanding
            || row.lifecycle_state == GroupLifecycleState::Disbanded
            || row.self_membership != SelfMembership::Member
            || row.leave_requested_at_ms.is_some()
            || row_profile(row).is_none()
        {
            return Err("conversation_not_reusable".to_string());
        }
        Ok(())
    }

    async fn project_status(
        &self,
        alert_id: &str,
        project: &str,
        account: &str,
        group: &GroupId,
        recipient: &str,
        payload: &str,
        status: LocalSendStatus,
        prior: PhaseAttempts,
        previous: Option<&Value>,
    ) -> Result<Value, String> {
        let group_hex = group.to_string();
        let (disposition, published, message_ids, detail) = match status {
            LocalSendStatus::Queued { message_id_hex }
            | LocalSendStatus::EngineOwned { message_id_hex } => {
                ("accepted_pending", 0, vec![message_id_hex], None)
            }
            LocalSendStatus::Completed(summary) => {
                let disposition = match summary.accept_disposition {
                    SendAcceptDisposition::Published => "published",
                    SendAcceptDisposition::AcceptedPending => "accepted_pending",
                    SendAcceptDisposition::CompletionUnknown => "completion_unknown",
                };
                (disposition, summary.published, summary.message_ids, None)
            }
            LocalSendStatus::Rejected => ("rejected", 0, Vec::new(), None),
            LocalSendStatus::RefusedNewMembers => {
                ("rejected", 0, Vec::new(), Some("refused_new_members"))
            }
        };
        let previous_message = previous
            .and_then(|value| {
                value
                    .get("message_state")
                    .or_else(|| value.get("message_phase"))
            })
            .and_then(Value::as_str);
        let (disposition, message_ids) = if previous_message == Some("relay_accepted") {
            let ids = if message_ids.is_empty() {
                previous
                    .and_then(|value| value.get("message_ids"))
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or(message_ids)
            } else {
                message_ids
            };
            ("published", ids)
        } else {
            (disposition, message_ids)
        };
        let message_published = disposition == "published";
        let roster = previous
            .and_then(recorded_recipients)
            .unwrap_or_else(|| vec![recipient.to_string()]);
        let mut per_recipient = Vec::new();
        let tokens = if message_published {
            let mut total = 0_i64;
            for id in &roster {
                match self.recipient_token_count(account, group, id).await {
                    Ok(count) => {
                        total = total.saturating_add(count);
                        per_recipient.push(json!({"account": id, "tokens": count}));
                    }
                    Err(_) => {
                        total = -1;
                        break;
                    }
                }
            }
            total
        } else {
            0
        };
        let _ = push_trace::operation_push_failure();
        let (push, evidence) = classify_push(message_published, tokens);
        let stored_project = previous
            .and_then(|value| value.get("project"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or(project);
        let mut value = json!({
            "operation_id": alert_id,
            "project": stored_project,
            "account": account,
            "recipient": recipient,
            "group": group_hex,
            "operation_type": "application_message",
            "payload_sha256": payload,
            "disposition": disposition,
            "message_phase": message_phase_name(disposition),
            "message_state": message_phase_name(disposition),
            "published": published,
            "message_ids": message_ids,
            "push": push,
            "push_state": push,
            "push_evidence": evidence,
            "push_error": Value::Null,
            "push_event_id": Value::Null,
            "push_attempts": Value::Null,
            "status_detail": detail,
        });
        if let Some(object) = value.as_object_mut() {
            let ids = object.get("message_ids").cloned().unwrap_or(Value::Null);
            let first = ids
                .as_array()
                .and_then(|items| items.first())
                .cloned()
                .unwrap_or(Value::Null);
            object.insert("message_event_id".to_string(), first);
            if roster.len() > 1 {
                object.insert("recipients".to_string(), json!(roster));
                object.insert("recipient_tokens".to_string(), json!(per_recipient));
            }
            if let Some(previous) = previous {
                if let Some(generation) = previous.get("membership_generation") {
                    object.insert("membership_generation".to_string(), generation.clone());
                }
                if let Some(devices) = previous.get("device_authorization") {
                    object.insert("device_authorization".to_string(), devices.clone());
                }
            }
        }
        self.finish_record(value, prior)
    }

    fn finish_record(&self, mut value: Value, prior: PhaseAttempts) -> Result<Value, String> {
        let message = value
            .get("message_phase")
            .and_then(Value::as_str)
            .unwrap_or("completion_unknown")
            .to_string();
        let push = value
            .get("push")
            .and_then(Value::as_str)
            .unwrap_or("not_attempted")
            .to_string();
        let (attempts, decision) = advance_phase(&message, &push, prior, unix_ms());
        if let Some(object) = value.as_object_mut() {
            object.insert("push".to_string(), json!(decision.push_phase));
            object.insert("hold".to_string(), json!(decision.hold));
            object.insert("retry_after_ms".to_string(), json!(decision.delay_ms));
            object.insert(
                "preserve_message".to_string(),
                json!(decision.preserve_message),
            );
            object.insert("terminal".to_string(), json!(decision.terminal));
            object.insert("message_attempts".to_string(), json!(attempts.message));
            object.insert("unknown_attempts".to_string(), json!(attempts.unknown));
            object.insert(
                "token_wait_attempts".to_string(),
                json!(attempts.token_wait),
            );
            object.insert(
                "unobservable_attempts".to_string(),
                json!(attempts.unobservable),
            );
            object.insert("started_at_ms".to_string(), json!(attempts.started_at_ms));
            let updated_at_ms = unix_ms();
            object.insert("updated_at_ms".to_string(), json!(updated_at_ms));
            object.insert(
                "operation_age_ms".to_string(),
                json!(updated_at_ms.saturating_sub(attempts.started_at_ms)),
            );
            object.insert("settled".to_string(), json!(!decision.hold));
            object.insert("reconcile".to_string(), json!(decision.hold));
            object.insert("message_state".to_string(), json!(message));
            object.insert("push_state".to_string(), json!(decision.push_phase));
            if !object.contains_key("push_event_id") {
                object.insert("push_event_id".to_string(), Value::Null);
            }
            if !object.contains_key("push_attempts") {
                object.insert("push_attempts".to_string(), Value::Null);
            }
            let evidence = object
                .get("push_evidence")
                .and_then(Value::as_str)
                .map(transport_evidence)
                .unwrap_or("not_observed");
            let project = object
                .get("project")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let operation_id = object
                .get("operation_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let message_event_id = object
                .get("message_event_id")
                .cloned()
                .unwrap_or(Value::Null);
            let detail = object
                .get("status_detail")
                .and_then(Value::as_str)
                .filter(|value| {
                    !value.is_empty()
                        && value.len() <= 80
                        && value
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
                })
                .map(str::to_string);
            let contract = operation_contract(
                &project,
                &operation_id,
                &message,
                message_event_id,
                decision.push_phase,
                evidence,
                detail.as_deref(),
                decision.hold,
                decision.delay_ms,
                attempts.started_at_ms,
                updated_at_ms,
                attempts,
            );
            object.insert("operation".to_string(), contract);
        }
        Ok(value)
    }

    /// MDK's view of whether this account's group changes were refused.
    /// `None` from MDK means nothing is owed and nothing was refused.
    pub async fn group_was_accepted(&self, account: &str, group_hex: &str) -> Result<bool, String> {
        let account = account_hex(account)?;
        let group = group_id(group_hex)?;
        match self
            .runtime
            .group_commit_delivery(&account, &group)
            .await
            .map_err(safe_error)?
        {
            None => Ok(true),
            Some(delivery) => Ok(delivery.refused_relays.is_empty()),
        }
    }

    pub async fn sees_recipient_token(
        &self,
        account: &str,
        group_hex: &str,
        recipient: &str,
        fingerprint: &str,
    ) -> Result<bool, String> {
        let account = account_hex(account)?;
        let recipient = account_hex(recipient)?;
        let group = group_id(group_hex)?;
        let info = self
            .runtime
            .group_push_debug_info(&account, &group)
            .await
            .map_err(safe_error)?;
        Ok(info.tokens.iter().any(|token| {
            token.member_id_hex.eq_ignore_ascii_case(&recipient)
                && token.member_matches_active_leaf
                && token.token_fingerprint == fingerprint
        }))
    }

    async fn recipient_token_count(
        &self,
        account: &str,
        group: &GroupId,
        recipient: &str,
    ) -> Result<i64, String> {
        let info: GroupPushDebugInfo = self
            .runtime
            .group_push_debug_info(account, group)
            .await
            .map_err(safe_error)?;
        let observations: Vec<TokenObservation<'_>> = info
            .tokens
            .iter()
            .map(|token| TokenObservation {
                member_id_hex: token.member_id_hex.as_str(),
                active_leaf: token.active_leaf,
                member_matches_active_leaf: token.member_matches_active_leaf,
            })
            .collect();
        Ok(active_recipient_tokens(&observations, recipient))
    }

    pub async fn sync(&self) -> Result<(), String> {
        self.runtime.catch_up_accounts().await.map_err(safe_error)
    }

    /// One explicit history repair. This is the same ingest path as catch-up,
    /// queried from the beginning of the account's relay history.
    pub async fn repair_history(&self, account: &str) -> Result<(), String> {
        let account = account_hex(account)?;
        self.runtime
            .repair_full_history(&account)
            .await
            .map_err(safe_error)
    }

    pub async fn shutdown(&self) -> Result<(), String> {
        self.runtime.shutdown_and_close().await.map_err(safe_error)
    }

    fn started_path(&self, alert_id: &str) -> PathBuf {
        self.boundary.join(format!("{alert_id}.started"))
    }

    fn journal(&self) -> Result<std::sync::MutexGuard<'_, journal::Journal>, String> {
        let guard = self
            .journal
            .lock()
            .map_err(|_| "boundary_lock".to_string())?;
        if guard.poisoned() {
            return Err("boundary_durable_failure".to_string());
        }
        Ok(guard)
    }

    fn read_binding(&self, alert_id: &str) -> Result<Option<Value>, String> {
        Ok(self.journal()?.get(alert_id))
    }

    fn write_record(&self, alert_id: &str, value: &Value) -> Result<(), String> {
        self.journal()?.record(alert_id, value)?;
        let _ = fs::remove_file(self.started_path(alert_id));
        self.prune_journals()
    }

    async fn recover_submit_error(
        &self,
        alert_id: &str,
        project: &str,
        account: &str,
        group: &GroupId,
        recipient: &str,
        group_hex: &str,
        payload: &str,
        prior: PhaseAttempts,
        intent: &Value,
        error: marmot_app::AppError,
    ) -> Result<Value, String> {
        let status = self.runtime.local_send_status(account, group, alert_id);
        match (
            failed_submit_decision(
                classify_submit_error(&error),
                status.as_ref().ok().map(|value| value.is_some()),
            ),
            status,
        ) {
            (_, Ok(Some(status))) => {
                let value = self
                    .project_status(
                        alert_id,
                        project,
                        account,
                        group,
                        recipient,
                        payload,
                        status,
                        prior,
                        Some(intent),
                    )
                    .await?;
                self.write_record(alert_id, &value)?;
                Ok(value)
            }
            (FailedSubmit::Resubmit, Ok(None)) => {
                self.forget_unadmitted(alert_id)?;
                Err(safe_error(error))
            }
            _ => self.mark_unknown(
                alert_id,
                project,
                account,
                recipient,
                group_hex,
                payload,
                prior,
                "submit_ambiguous",
            ),
        }
    }

    fn mark_unknown(
        &self,
        alert_id: &str,
        project: &str,
        account: &str,
        recipient: &str,
        group_hex: &str,
        payload: &str,
        prior: PhaseAttempts,
        detail: &str,
    ) -> Result<Value, String> {
        let mut value = unknown_value(alert_id, project, account, recipient, group_hex, payload);
        if let Some(object) = value.as_object_mut() {
            object.insert("status_detail".to_string(), json!(detail));
        }
        let value = self.finish_record(value, prior)?;
        self.write_record(alert_id, &value)?;
        Ok(value)
    }

    fn forget_unadmitted(&self, alert_id: &str) -> Result<(), String> {
        let mut journal = self.journal()?;
        if journal.disposition(alert_id).as_deref() == Some("submitting") {
            journal.release(alert_id)?;
        }
        Ok(())
    }

    fn prune_journals(&self) -> Result<(), String> {
        // Operation files are the deduplication index. They stay after the
        // ciphertext is gone so a retired alert id cannot be encrypted again.
        Ok(())
    }

    fn started(&self, alert_id: &str) -> Result<bool, String> {
        Ok(self.started_path(alert_id).exists())
    }

    fn conversation_path(&self) -> PathBuf {
        self.boundary.join("conversations.json")
    }

    fn conversations(&self) -> Result<Value, String> {
        let path = self.conversation_path();
        if !path.exists() {
            return Ok(json!({}));
        }
        let bytes = fs::read(&path).map_err(|error| format!("boundary_read: {error}"))?;
        serde_json::from_slice(&bytes).map_err(|_| "boundary_corrupt".to_string())
    }

    fn conversation_state(&self, key: &str) -> Result<ConversationState, String> {
        let value = self.conversations()?;
        Ok(match value.get(key) {
            Some(Value::String(group)) if !group.is_empty() => {
                ConversationState::Established(group.clone())
            }
            Some(Value::Object(object)) => {
                let group = object
                    .get("group_id")
                    .and_then(Value::as_str)
                    .filter(|group| !group.is_empty())
                    .map(str::to_string);
                if let Some(group) = group {
                    ConversationState::Established(group)
                } else if object.get("phase").and_then(Value::as_str) == Some("intending") {
                    ConversationState::Intending {
                        empty_lookups: object
                            .get("empty_lookups")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        started_at_ms: object
                            .get("started_at_ms")
                            .and_then(Value::as_i64)
                            .unwrap_or_else(unix_ms),
                    }
                } else {
                    ConversationState::Absent
                }
            }
            _ => ConversationState::Absent,
        })
    }

    fn remember_group(&self, key: &str, group: &str) -> Result<(), String> {
        self.remember_explicit_group(key, group, &[], None)
    }

    fn remember_explicit_group(
        &self,
        key: &str,
        group: &str,
        recipients: &[String],
        generation: Option<u64>,
    ) -> Result<(), String> {
        let mut value = self.conversations()?;
        let previous = value.get(key).cloned();
        let mut record = stamp_roster(
            json!({"group_id": group, "phase": "established"}),
            recipients,
        );
        if let Some(object) = record.as_object_mut() {
            let same_group = previous
                .as_ref()
                .and_then(|row| row.get("group_id"))
                .and_then(Value::as_str)
                .is_some_and(|saved| saved.eq_ignore_ascii_case(group));
            let generation = if let Some(generation) = generation {
                generation
            } else if same_group {
                previous
                    .as_ref()
                    .and_then(|row| row.get("membership_generation"))
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
            } else {
                1
            };
            object.insert("membership_generation".to_string(), json!(generation));
            if same_group {
                if let Some(devices) = previous
                    .as_ref()
                    .and_then(|row| row.get("device_authorization"))
                {
                    object.insert("device_authorization".to_string(), devices.clone());
                }
            }
        }
        if let Some(object) = value.as_object_mut() {
            object.insert(key.to_owned(), record);
        }
        journal::atomic_json(&self.conversation_path(), &value)
    }

    fn roster_for_group(&self, account: &str, group: &str, hinted: &str) -> Vec<String> {
        let hinted = hinted.to_ascii_lowercase();
        let Ok(document) = self.conversations() else {
            return vec![hinted];
        };
        let Some(records) = document.as_object() else {
            return vec![hinted];
        };
        for (key, value) in records {
            if !key.starts_with(&format!("{account}:")) {
                continue;
            }
            let Some(saved) = value.get("group_id").and_then(Value::as_str) else {
                continue;
            };
            if !saved.eq_ignore_ascii_case(group) {
                continue;
            }
            if let Some(roster) = recorded_recipients(value) {
                if roster.iter().any(|id| id.eq_ignore_ascii_case(&hinted)) {
                    return roster;
                }
            }
        }
        vec![hinted]
    }

    fn mark_intending(&self, key: &str) -> Result<(), String> {
        if matches!(
            self.conversation_state(key)?,
            ConversationState::Established(_) | ConversationState::Intending { .. }
        ) {
            return Ok(());
        }
        let mut value = self.conversations()?;
        if let Some(object) = value.as_object_mut() {
            object.insert(
                key.to_owned(),
                json!({"phase": "intending", "started_at_ms": unix_ms(), "empty_lookups": 0}),
            );
        }
        journal::atomic_json(&self.conversation_path(), &value)
    }

    fn note_empty_lookup(&self, key: &str) -> Result<(), String> {
        let ConversationState::Intending {
            empty_lookups,
            started_at_ms,
        } = self.conversation_state(key)?
        else {
            return Ok(());
        };
        let mut value = self.conversations()?;
        if let Some(object) = value.as_object_mut() {
            object.insert(
                key.to_owned(),
                json!({
                    "phase": "intending",
                    "started_at_ms": started_at_ms,
                    "empty_lookups": empty_lookups.saturating_add(1)
                }),
            );
        }
        journal::atomic_json(&self.conversation_path(), &value)
    }

    fn onboard_path(&self, operation_id: &str) -> PathBuf {
        self.boundary
            .join("onboard")
            .join(format!("{operation_id}.json"))
    }

    fn read_onboard(&self, operation_id: &str) -> Result<Option<Value>, String> {
        let path = self.onboard_path(operation_id);
        if !path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&path).map_err(|error| format!("boundary_read: {error}"))?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| "boundary_corrupt".to_string())
    }

    fn write_onboard(&self, value: &Value) -> Result<(), String> {
        let operation_id = value
            .get("operation_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "operation_id_invalid".to_string())?;
        journal::atomic_json(&self.onboard_path(operation_id), value)
    }

    fn epoch_path(&self) -> PathBuf {
        self.boundary.join("storage-epoch.json")
    }

    fn adopted_accounts(&self) -> Result<Vec<String>, String> {
        let path = self.epoch_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let bytes = fs::read(&path).map_err(|error| format!("boundary_read: {error}"))?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| "boundary_corrupt".to_string())?;
        Ok(value
            .get("accounts")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|item| item.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default())
    }

    fn adopt_account(&self, account: &str) -> Result<(), String> {
        let mut accounts = self.adopted_accounts()?;
        if !accounts.iter().any(|item| item == account) {
            accounts.push(account.to_string());
            accounts.sort();
        }
        journal::atomic_json(&self.epoch_path(), &json!({"accounts": accounts}))
    }

    fn managed_accounts(&self) -> Result<Vec<ManagedAccount>, String> {
        self.runtime
            .accounts()
            .managed_accounts()
            .map_err(safe_error)
    }

    fn account_in_storage(&self, account: &str) -> bool {
        self.managed_accounts()
            .ok()
            .into_iter()
            .flatten()
            .any(|item| item.account_id_hex.eq_ignore_ascii_case(account))
    }

    async fn evidence(
        &self,
        account: &str,
        recipient: &str,
        group: &str,
    ) -> Result<IdentityEvidence, String> {
        let managed = self.managed_accounts()?;
        let current: Vec<String> = managed
            .iter()
            .map(|item| item.account_id_hex.to_ascii_lowercase())
            .collect();
        let adopted = self.adopted_accounts()?;
        let account_in_storage = current.iter().any(|item| item == account);
        let device_can_sign = managed.iter().any(|item| {
            item.account_id_hex.eq_ignore_ascii_case(account)
                && item.local_signing
                && !item.signed_out
                && !item.unlinked
        });
        let storage_matches = if adopted.is_empty() {
            true
        } else if current.is_empty() {
            false
        } else {
            adopted
                .iter()
                .all(|id| current.iter().any(|item| item == id))
        };
        let group_available = if group.is_empty() {
            None
        } else {
            match self.member_accounts(account, group).await {
                Ok(members) => {
                    let ids: Vec<String> = members
                        .into_iter()
                        .filter(|(_, devices)| *devices > 0)
                        .map(|(id, _)| id)
                        .collect();
                    let roster = self.roster_for_group(account, group, recipient);
                    let refs = roster.iter().map(String::as_str).collect::<Vec<_>>();
                    Some(authorize_explicit_roster(&ids, account, &refs).is_ok())
                }
                Err(_) => Some(false),
            }
        };
        Ok(IdentityEvidence {
            account_in_storage,
            device_can_sign,
            storage_matches,
            group_available,
        })
    }
}

enum ConversationState {
    Absent,
    Intending {
        empty_lookups: i64,
        started_at_ms: i64,
    },
    Established(String),
}

fn operation_contract(
    project: &str,
    operation_id: &str,
    message: &str,
    message_event_id: Value,
    push_phase: &str,
    evidence: &str,
    error: Option<&str>,
    hold: bool,
    delay_ms: i64,
    started_at_ms: i64,
    updated_at_ms: i64,
    attempts: PhaseAttempts,
) -> Value {
    let retry_after_ms = if hold { json!(delay_ms) } else { Value::Null };
    let admitted = matches!(message, "relay_accepted" | "accepted_pending" | "rejected");
    json!({
        "projectId": project,
        "operationId": operation_id,
        "messageState": message,
        "messageEventId": message_event_id,
        "pushState": push_phase,
        "pushEventId": Value::Null,
        "evidence": evidence,
        "error": error,
        "disposition": if hold { "reconcile" } else { "settled" },
        "retryAtMs": retry_after_ms.clone(),
        "retryAfterMs": retry_after_ms,
        "phoneDelivery": false,
        "startedAtMs": started_at_ms,
        "updatedAtMs": updated_at_ms,
        "messageSubmissions": if admitted { json!(1) } else { Value::Null },
        "messagePublications": Value::Null,
        "messageReconciles": if message == "accepted_pending" {
            json!(attempts.message)
        } else {
            Value::Null
        },
        "ambiguousReconciles": if matches!(message, "completion_unknown" | "prepared") {
            json!(attempts.unknown)
        } else {
            Value::Null
        },
        "tokenWaits": if push_phase == "token_unavailable" {
            json!(attempts.token_wait)
        } else {
            Value::Null
        },
        "pushPublications": Value::Null,
        "pushReconciles": if push_phase == "unobservable" {
            json!(attempts.unobservable)
        } else {
            Value::Null
        }
    })
}

fn upstream_of(status: Option<&LocalSendStatus>) -> UpstreamSend {
    match status {
        None => UpstreamSend::Absent,
        Some(LocalSendStatus::Queued { .. }) => UpstreamSend::Queued,
        Some(LocalSendStatus::EngineOwned { .. }) => UpstreamSend::EngineOwned,
        Some(LocalSendStatus::Completed(summary)) => match summary.accept_disposition {
            SendAcceptDisposition::Published => UpstreamSend::Published,
            SendAcceptDisposition::AcceptedPending => UpstreamSend::AcceptedPending,
            SendAcceptDisposition::CompletionUnknown => UpstreamSend::CompletionUnknown,
        },
        Some(LocalSendStatus::Rejected | LocalSendStatus::RefusedNewMembers) => {
            UpstreamSend::Rejected
        }
    }
}

fn stored_phase(value: &Value) -> Option<StoredSend> {
    Some(match value.get("disposition").and_then(Value::as_str)? {
        "submitting" => StoredSend::Submitting,
        "accepted_pending" => StoredSend::Pending,
        "published" => StoredSend::Published,
        "rejected" => StoredSend::Rejected,
        "completion_unknown" => StoredSend::CompletionUnknown,
        _ => return None,
    })
}

fn read_attempts(value: &Value) -> PhaseAttempts {
    PhaseAttempts {
        message: value
            .get("message_attempts")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        unknown: value
            .get("unknown_attempts")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        token_wait: value
            .get("token_wait_attempts")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        unobservable: value
            .get("unobservable_attempts")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        started_at_ms: value
            .get("started_at_ms")
            .and_then(Value::as_i64)
            .unwrap_or(0),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubmitFailure {
    ProvenNonAdmission,
    Ambiguous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FailedSubmit {
    Resubmit,
    ProjectExisting,
    KeepUnknown,
}

/// Errors returned before `insert_local_submission`, from MDK `ca52a04`.
/// A timeout, a storage failure, or a panicked admission task can happen
/// after the row exists, so those stay ambiguous even when the lookup is empty.
fn classify_submit_error(error: &marmot_app::AppError) -> SubmitFailure {
    use marmot_app::AppError::*;
    match error {
        InvalidAppMessagePayload(_)
        | GroupRemoved(_)
        | GroupDisbanding(_)
        | UserBlocked
        | UnknownGroup(_)
        | InvalidEditTarget
        | MessageDraftRevisionConflict
        | InvalidMessageDraft(_)
        | MediaReferenceStaleEpoch { .. }
        | MediaReferenceEpochUnsettled { .. } => SubmitFailure::ProvenNonAdmission,
        _ => SubmitFailure::Ambiguous,
    }
}

fn failed_submit_decision(class: SubmitFailure, status_present: Option<bool>) -> FailedSubmit {
    match (class, status_present) {
        (_, Some(true)) => FailedSubmit::ProjectExisting,
        (SubmitFailure::ProvenNonAdmission, Some(false)) => FailedSubmit::Resubmit,
        _ => FailedSubmit::KeepUnknown,
    }
}

fn journal_identity_matches(
    value: &Value,
    project: &str,
    account: &str,
    recipients: &[String],
    group: &str,
    payload: &str,
) -> bool {
    if let Some(stored_project) = value.get("project").and_then(Value::as_str) {
        if !stored_project.is_empty() && !project.is_empty() && stored_project != project {
            return false;
        }
    }
    if let Some(kind) = value.get("operation_type").and_then(Value::as_str) {
        if kind != "application_message" {
            return false;
        }
    }
    match (
        value.get("account").and_then(Value::as_str),
        value.get("recipient").and_then(Value::as_str),
        value.get("group").and_then(Value::as_str),
        value.get("payload_sha256").and_then(Value::as_str),
    ) {
        (
            Some(stored_account),
            Some(stored_recipient),
            Some(stored_group),
            Some(stored_payload),
        ) => {
            stored_account.eq_ignore_ascii_case(account)
                && recipient_identity(value, stored_recipient, recipients)
                && stored_group.eq_ignore_ascii_case(group)
                && stored_payload == payload
                && generation_identity(value)
        }
        // A legacy row with no recipient is not bound to whoever is configured now.
        _ => false,
    }
}

/// A stored roster is the whole set. The stored recipient only has to belong
/// to that set. A row with no roster authorizes its one recipient field.
fn recipient_identity(value: &Value, stored_recipient: &str, recipients: &[String]) -> bool {
    match recorded_recipients(value) {
        Some(stored) => {
            stored_roster_matches(Some(&stored), recipients)
                && recipients
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(stored_recipient))
        }
        None => recipients.len() == 1 && stored_recipient.eq_ignore_ascii_case(&recipients[0]),
    }
}

/// An old row has no generation and still matches a retry of that same row.
/// A row that records a generation keeps it; callers do not supply a newer one.
fn generation_identity(value: &Value) -> bool {
    value
        .get("membership_generation")
        .map(|generation| generation.as_u64().is_some_and(|generation| generation > 0))
        .unwrap_or(true)
}

fn unknown_value(
    alert_id: &str,
    project: &str,
    account: &str,
    recipient: &str,
    group: &str,
    payload: &str,
) -> Value {
    json!({
        "operation_id": alert_id,
        "project": project,
        "account": account,
        "recipient": recipient,
        "group": group,
        "operation_type": "application_message",
        "payload_sha256": payload,
        "disposition": "completion_unknown",
        "message_phase": "completion_unknown",
        "published": 0,
        "message_ids": [],
        "message_event_id": Value::Null,
        "push": "not_attempted",
        "push_event_id": Value::Null,
        "push_evidence": "not_attempted",
        "push_error": Value::Null
    })
}

fn message_phase_name(disposition: &str) -> &'static str {
    match disposition {
        "published" => "relay_accepted",
        "accepted_pending" | "submitting" => "accepted_pending",
        "rejected" => "rejected",
        _ => "completion_unknown",
    }
}

fn identity_name(step: IdentityStep) -> &'static str {
    match step {
        IdentityStep::UseCached => "use_cached",
        IdentityStep::Import => "import",
        IdentityStep::ExplicitOnboard => "explicit_onboard",
        IdentityStep::SenderMismatch => "sender_identity_mismatch",
        IdentityStep::RecipientMismatch => "recipient_identity_mismatch",
        IdentityStep::RecipientUnbound => "recipient_identity_unbound",
        IdentityStep::StorageMissing => "mdk_storage_missing",
        IdentityStep::DeviceInvalid => "device_identity_invalid",
        IdentityStep::StorageReplaced => "mdk_storage_replaced",
        IdentityStep::GroupUnavailable => "conversation_unavailable",
    }
}

fn group_id(hex_id: &str) -> Result<GroupId, String> {
    let bytes = hex::decode(hex_id.trim()).map_err(|_| "group_id_invalid".to_string())?;
    if bytes.is_empty() {
        return Err("group_id_invalid".to_string());
    }
    Ok(GroupId::new(bytes))
}

fn normalize_group(value: &str) -> Result<String, String> {
    let bytes = hex::decode(value.trim()).map_err(|_| "group_id_invalid".to_string())?;
    if bytes.is_empty() {
        return Err("group_id_invalid".to_string());
    }
    Ok(hex::encode(bytes))
}

fn account_hex(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.starts_with("nsec") {
        return Err("account_invalid".to_string());
    }
    nostr::prelude::PublicKey::parse(trimmed)
        .map(|key| key.to_hex())
        .map_err(|_| "account_invalid".to_string())
}

fn payload_hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn operation_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == ':')
}

fn migration_view(id: &str, record: &ConversationMigration) -> Value {
    json!({
        "ok": true, "migrationId": id, "migrationStatus": record.phase,
        "sourceConversationId": record.source, "targetConversationId": record.target,
    })
}

fn only_recipient(members: &[String]) -> Result<String, String> {
    let [peer] = members else {
        return Err("exactly_one_recipient_account_required".into());
    };
    account_hex(peer)
}

fn account_list(members: &[String]) -> Result<Vec<String>, String> {
    if members.is_empty() || members.len() > 8 {
        return Err(if members.is_empty() {
            "exactly_one_recipient_account_required"
        } else {
            "recipient_limit"
        }
        .into());
    }
    let mut peers = Vec::new();
    for member in members {
        let peer = account_hex(member)?;
        if peers.iter().any(|item| item == &peer) {
            continue;
        }
        peers.push(peer);
    }
    if peers.is_empty() {
        return Err("exactly_one_recipient_account_required".into());
    }
    Ok(peers)
}

fn recorded_recipients(value: &Value) -> Option<Vec<String>> {
    value
        .get("recipients")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|item| item.to_ascii_lowercase())
                .collect()
        })
}

fn stamp_roster(mut value: Value, recipients: &[String]) -> Value {
    if recipients.len() > 1 {
        if let Some(object) = value.as_object_mut() {
            object.insert("recipients".to_string(), json!(recipients));
        }
    }
    value
}

fn roster_key(account: &str, operation_id: &str) -> String {
    format!("roster:{account}:{operation_id}")
}

fn roster_view(id: &str, record: &Value) -> Value {
    json!({
        "ok": true,
        "operationId": id,
        "phase": record["phase"],
        "sourceGroup": record["source"],
        "targetGroup": record["target"],
        "sourceRoster": record["source_roster"],
        "targetRoster": record["target_roster"],
        "membershipGeneration": record["generation_after"],
        "removalRevokesDecryptedMessages": false
    })
}

fn transition_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

fn string_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|item| item.to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

fn explicit_group_key(account: &str, recipients: &[String]) -> String {
    let mut peers: Vec<String> = recipients
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    peers.sort();
    format!("{account}:group:{}", peers.join(","))
}

fn row_profile(row: ChatListRow) -> Option<ConversationConfig> {
    let mode = match row.conversation_kind {
        ChatConversationKind::Direct => MarmotConversationMode::Direct,
        ChatConversationKind::Group => MarmotConversationMode::Group,
        ChatConversationKind::Unknown => return None,
    };
    Some(ConversationConfig {
        mode,
        name: row.group_name.trim().to_owned(),
    })
}

fn conversation_key(account: &str, peer: &str) -> String {
    format!("{account}:{peer}")
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn crash_after(point: &str) -> Result<(), String> {
    if std::env::var("WATCHDOG_MARMOT_CRASH_AT").ok().as_deref() != Some(point) {
        return Ok(());
    }
    if std::env::var("WATCHDOG_MARMOT_CRASH_EXIT").ok().as_deref() == Some("1") {
        exit_at_crash_point(point);
    }
    Err(format!("crash_injected:{point}"))
}

fn exit_at_crash_point(point: &str) -> ! {
    eprintln!("watchdog-marmot stopped at {point}");
    unsafe extern "C" {
        fn _exit(status: std::ffi::c_int) -> !;
    }
    // A process crash skips C exit handlers. Those handlers can dismantle
    // OpenSSL while MDK workers still use SQLCipher.
    // SAFETY: POSIX _exit terminates the current process without those handlers.
    unsafe { _exit(75) }
}

fn safe_error(error: impl ToString) -> String {
    let text = error.to_string();
    let lower = text.to_ascii_lowercase();
    if lower.contains("nsec")
        || text.contains("nsec1")
        || lower.contains("token")
        || lower.contains("bearer")
    {
        return "marmot_app_error".to_string();
    }
    if lower.contains("direct_conversation_index_not_ready") {
        return "direct_conversation_index_not_ready".to_string();
    }
    let mut cleaned = String::new();
    let mut hex_run = String::new();
    for ch in text.chars() {
        if ch.is_ascii_hexdigit() {
            hex_run.push(ch);
            continue;
        }
        push_redacted(&mut cleaned, &hex_run);
        hex_run.clear();
        cleaned.push(ch);
    }
    push_redacted(&mut cleaned, &hex_run);
    let trimmed: String = cleaned.chars().take(180).collect();
    if trimmed.is_empty() {
        "marmot_app_error".to_string()
    } else {
        trimmed
    }
}

fn push_redacted(out: &mut String, hex_run: &str) {
    if hex_run.len() >= 32 {
        out.push_str("[redacted]");
    } else {
        out.push_str(hex_run);
    }
}

fn restrict(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("boundary_mode: {error}"))?;
    }
    let _ = path;
    Ok(())
}

fn restrict_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("marmot_root: {error}"))?;
    }
    let _ = path;
    Ok(())
}

fn exclusive_lock(file: &File) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        extern "C" {
            fn flock(fd: i32, operation: i32) -> i32;
        }
        const LOCK_EX: i32 = 2;
        const LOCK_NB: i32 = 4;
        unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        true
    }
}

#[cfg(test)]
mod admission_tests {
    use super::{
        classify_submit_error, failed_submit_decision, journal_identity_matches, FailedSubmit,
        SubmitFailure,
    };
    use marmot_app::AppError;
    use serde_json::json;

    fn bound(recipient: &str, payload: &str) -> serde_json::Value {
        json!({
            "project": "smartflowsocial",
            "account": "aa",
            "recipient": recipient,
            "group": "bb",
            "operation_type": "application_message",
            "payload_sha256": payload,
            "disposition": "published"
        })
    }

    #[test]
    fn only_a_pre_admission_validation_error_may_be_submitted_again() {
        let validation = AppError::InvalidAppMessagePayload("empty text".into());
        let timeout = AppError::AccountWorkerResponseTimedOut;
        let panicked = AppError::BlockingTask("admission task panicked".into());
        let disk = AppError::Io(std::io::Error::new(
            std::io::ErrorKind::Other,
            "no space left on device",
        ));
        assert_eq!(
            classify_submit_error(&validation),
            SubmitFailure::ProvenNonAdmission
        );
        assert_eq!(classify_submit_error(&timeout), SubmitFailure::Ambiguous);
        assert_eq!(classify_submit_error(&panicked), SubmitFailure::Ambiguous);
        assert_eq!(classify_submit_error(&disk), SubmitFailure::Ambiguous);
        assert_eq!(
            classify_submit_error(&AppError::GroupRemoved("member left".into())),
            SubmitFailure::ProvenNonAdmission
        );
        assert_eq!(
            classify_submit_error(&AppError::UnknownGroup("missing".into())),
            SubmitFailure::ProvenNonAdmission
        );
        assert_eq!(
            classify_submit_error(&AppError::Publish("relay timeout".into())),
            SubmitFailure::Ambiguous
        );
        assert_eq!(
            classify_submit_error(&AppError::TransportClosed),
            SubmitFailure::Ambiguous
        );
        assert_eq!(
            failed_submit_decision(SubmitFailure::ProvenNonAdmission, None),
            FailedSubmit::KeepUnknown
        );
        assert_eq!(
            failed_submit_decision(SubmitFailure::Ambiguous, Some(false)),
            FailedSubmit::KeepUnknown
        );
        assert_eq!(
            failed_submit_decision(SubmitFailure::ProvenNonAdmission, Some(false)),
            FailedSubmit::Resubmit
        );
        assert_eq!(
            failed_submit_decision(SubmitFailure::Ambiguous, Some(false)),
            FailedSubmit::KeepUnknown
        );
        assert_eq!(
            failed_submit_decision(SubmitFailure::Ambiguous, None),
            FailedSubmit::KeepUnknown
        );
        assert_eq!(
            failed_submit_decision(SubmitFailure::ProvenNonAdmission, Some(true)),
            FailedSubmit::ProjectExisting
        );
        assert_eq!(
            failed_submit_decision(SubmitFailure::Ambiguous, Some(true)),
            FailedSubmit::ProjectExisting
        );
    }

    #[test]
    fn a_different_recipient_does_not_reuse_a_released_operation() {
        let mut released = bound("cc", "payload");
        released["disposition"] = json!("released");
        assert!(journal_identity_matches(
            &released,
            "smartflowsocial",
            "aa",
            &one("cc"),
            "bb",
            "payload"
        ));
        assert!(!journal_identity_matches(
            &released,
            "smartflowsocial",
            "aa",
            &one("dd"),
            "bb",
            "payload"
        ));
        assert!(!journal_identity_matches(
            &bound("cc", "payload"),
            "smartflowsocial",
            "ff",
            &one("cc"),
            "bb",
            "payload"
        ));
        assert!(!journal_identity_matches(
            &bound("cc", "payload"),
            "smartflowsocial",
            "aa",
            &one("cc"),
            "ee",
            "payload"
        ));
        assert!(!journal_identity_matches(
            &bound("cc", "payload"),
            "smartflowsocial",
            "aa",
            &one("cc"),
            "bb",
            "other"
        ));
        assert!(!journal_identity_matches(
            &bound("cc", "payload"),
            "nostrmash",
            "aa",
            &one("cc"),
            "bb",
            "payload"
        ));
        let legacy = json!({
            "project": "smartflowsocial",
            "account": "aa",
            "group": "bb",
            "payload_sha256": "payload",
            "disposition": "published"
        });
        assert!(
            !journal_identity_matches(
                &legacy,
                "smartflowsocial",
                "aa",
                &one("cc"),
                "bb",
                "payload"
            ),
            "a legacy row was bound to a newly configured recipient"
        );
        let grouped = json!({
            "project": "smartflowsocial",
            "account": "aa",
            "recipient": "bb",
            "recipients": ["bb", "cc"],
            "group": "group",
            "operation_type": "application_message",
            "payload_sha256": "payload",
            "membership_generation": 1
        });
        assert!(journal_identity_matches(
            &grouped,
            "smartflowsocial",
            "aa",
            &vec!["cc".to_string(), "bb".to_string()],
            "group",
            "payload"
        ));
        assert!(!journal_identity_matches(
            &grouped,
            "smartflowsocial",
            "aa",
            &one("bb"),
            "group",
            "payload"
        ));
    }

    fn one(recipient: &str) -> Vec<String> {
        vec![recipient.to_string()]
    }

    #[test]
    fn a_historical_operation_does_not_grow_into_a_group() {
        let historical = json!({"recipient": "aa"});
        let many = vec!["aa".to_string(), "bb".to_string()];
        assert!(super::recorded_recipients(&historical).is_none());
        assert!(!watchdog_core::group_auth::stored_roster_matches(
            None, &many
        ));
        let stored = super::stamp_roster(historical, &many);
        let recorded = super::recorded_recipients(&stored).unwrap();
        assert!(watchdog_core::group_auth::stored_roster_matches(
            Some(&recorded),
            &vec!["bb".to_string(), "aa".to_string()],
        ));
        assert!(!watchdog_core::group_auth::stored_roster_matches(
            Some(&recorded),
            &["aa".to_string()],
        ));
    }
}

#[cfg(test)]
mod contract_tests {
    use super::operation_contract;
    use serde::{Deserialize, Serialize};
    use serde_json::{json, Value};
    use watchdog_core::marmot_recovery::{advance_phase, PhaseAttempts};

    const NOW: i64 = 1_700_000_000_000;
    const EVENT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn view(
        message: &str,
        event: Option<&str>,
        push: &str,
        evidence: &str,
        attempts: PhaseAttempts,
        hold: bool,
        delay_ms: i64,
    ) -> Value {
        operation_contract(
            "smartflowsocial",
            "alert-1",
            message,
            event.map(|value| json!(value)).unwrap_or(Value::Null),
            push,
            evidence,
            None,
            hold,
            delay_ms,
            attempts.started_at_ms,
            NOW,
            attempts,
        )
    }

    fn fixtures() -> Value {
        let (unobservable, unobservable_decision) = advance_phase(
            "relay_accepted",
            "unobservable",
            PhaseAttempts::default(),
            NOW,
        );
        let (pending, pending_decision) = advance_phase(
            "accepted_pending",
            "not_attempted",
            PhaseAttempts::default(),
            NOW,
        );
        let (unknown, unknown_decision) = advance_phase(
            "completion_unknown",
            "not_attempted",
            PhaseAttempts::default(),
            NOW,
        );
        let (waiting, waiting_decision) = advance_phase(
            "relay_accepted",
            "token_unavailable",
            PhaseAttempts::default(),
            NOW,
        );
        let (settled_wait, settled_decision) =
            advance_phase("relay_accepted", "token_unavailable", waiting, NOW);
        json!({
            "permanentUnobservablePush": view(
                "relay_accepted",
                Some(EVENT),
                unobservable_decision.push_phase,
                "not_observed",
                unobservable,
                unobservable_decision.hold,
                unobservable_decision.delay_ms,
            ),
            "messagePublicationUncertain": view(
                "accepted_pending",
                None,
                pending_decision.push_phase,
                "not_observed",
                pending,
                pending_decision.hold,
                pending_decision.delay_ms,
            ),
            "completionUnknown": view(
                "completion_unknown",
                None,
                unknown_decision.push_phase,
                "not_observed",
                unknown,
                unknown_decision.hold,
                unknown_decision.delay_ms,
            ),
            "missingRecipientToken": view(
                "relay_accepted",
                Some(EVENT),
                waiting_decision.push_phase,
                "token_availability_only",
                waiting,
                waiting_decision.hold,
                waiting_decision.delay_ms,
            ),
            "missingRecipientTokenSettled": view(
                "relay_accepted",
                Some(EVENT),
                settled_decision.push_phase,
                "token_availability_only",
                settled_wait,
                settled_decision.hold,
                settled_decision.delay_ms,
            )
        })
    }

    #[test]
    fn native_operation_fixtures_match_the_helper() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/native-operation-fixtures.json");
        let file: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture file")).unwrap();
        let built = fixtures();
        assert_eq!(file, built);
        for value in built.as_object().unwrap().values() {
            assert_eq!(value["projectId"], "smartflowsocial");
            assert_eq!(value["operationId"], "alert-1");
            assert!(value["messagePublications"].is_null());
            assert!(value["pushPublications"].is_null());
            assert!(value.get("messageAttempts").is_none());
            assert!(value["pushEventId"].is_null());
            assert_eq!(value["phoneDelivery"], false);
        }
        assert_eq!(built["permanentUnobservablePush"]["disposition"], "settled");
        assert_eq!(
            built["permanentUnobservablePush"]["messageState"],
            "relay_accepted"
        );
        assert_eq!(
            built["permanentUnobservablePush"]["pushState"],
            "unobservable"
        );
        assert_eq!(built["permanentUnobservablePush"]["messageSubmissions"], 1);
        assert!(built["permanentUnobservablePush"]["messageReconciles"].is_null());
        assert_eq!(built["permanentUnobservablePush"]["pushReconciles"], 1);
        assert!(built["permanentUnobservablePush"]["retryAfterMs"].is_null());
        assert_eq!(
            built["messagePublicationUncertain"]["disposition"],
            "reconcile"
        );
        assert_eq!(
            built["messagePublicationUncertain"]["messageState"],
            "accepted_pending"
        );
        assert_eq!(
            built["messagePublicationUncertain"]["messageSubmissions"],
            1
        );
        assert_eq!(built["messagePublicationUncertain"]["messageReconciles"], 1);
        assert_eq!(built["messagePublicationUncertain"]["retryAfterMs"], 15000);
        assert!(built["completionUnknown"]["messageSubmissions"].is_null());
        assert_eq!(built["completionUnknown"]["ambiguousReconciles"], 1);
        assert_eq!(built["completionUnknown"]["disposition"], "reconcile");
        assert_eq!(
            built["missingRecipientToken"]["messageState"],
            "relay_accepted"
        );
        assert_eq!(built["missingRecipientToken"]["disposition"], "reconcile");
        assert_eq!(built["missingRecipientToken"]["tokenWaits"], 1);
        assert_eq!(
            built["missingRecipientTokenSettled"]["disposition"],
            "settled"
        );
        assert_eq!(
            built["missingRecipientTokenSettled"]["messageState"],
            "relay_accepted"
        );
        assert_eq!(built["missingRecipientTokenSettled"]["tokenWaits"], 2);
        assert!(built["missingRecipientTokenSettled"]["retryAfterMs"].is_null());
    }
}
