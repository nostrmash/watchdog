use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;
use std::rc::Rc;

use cgka_traits::storage::GroupStorage;
use cgka_traits::{GroupId, KeyPackage, KeyPackageSource, MessageId, TransportMessage};
use marmot_worker_runtime::inbox::{self, InboxChoice};
use marmot_worker_runtime::marmot_failure::{Admission, Code, Failure, Stage};
use marmot_worker_runtime::publication::{self, revalidate_trigger_envelope};
use marmot_worker_runtime::push::{capability_identity, notification_gift_wrap, CapabilityId, Platform, TokenRecord};
use marmot_worker_runtime::{
    AttemptIdentity, KEY_PACKAGE_OPERATION, KEY_PACKAGE_RECOVERY,
    CapacityReading, ConversationConfig, ConversationMigration, HistoryManifest, MAX_DOCUMENT_BYTES, OperationTombstone, ServerRelays, Session, StoredWake,
    stamp_tombstone, verify_tombstone,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use worker::wasm_bindgen::{closure::ScopedClosure, JsCast, JsValue};
use worker::*;

use crate::cas::commit_won;
use crate::relay;

mod activation;
mod commands;
mod respond;
mod granular;

use commands::dispatch;

const ACCOUNT: &str = "self";
const MAX_BODY: usize = 256 * 1024;
const MAX_HISTORY_BUCKET: usize = 256;
const MAX_SEALED_ACCOUNT_BYTES: usize = 1_500_000;
const MAX_TRIGGER_ATTEMPTS: usize = 3;
const MAX_PUSH_AGE_MS: u64 = 900_000;

#[durable_object]
pub struct MarmotSender {
    state: State,
    sql: AccountSql,
    storage_key: Option<[u8; 32]>,
    operator_token: String,
    allow_loopback: bool,
    activation: Option<activation::Activation>,
}

struct Gate {
    response: Value,
    publish: Option<Publish>,
    pull: Option<Pull>,
    hide: bool,
    follow_push: bool,
}

struct GateFailure {
    stage: Stage,
    detail: String,
    admission_observation: Option<AdmissionObservation>,
    native_refusal_reason: Option<&'static str>,
    mwg5_refusal_progress: bool,
}

#[derive(Clone, Copy, Serialize)]
struct AdmissionObservation {
    check: &'static str,
    reason: &'static str,
}

impl GateFailure {
    fn at(stage: Stage) -> impl Fn(String) -> Self + Copy {
        move |detail| {
            let admission_observation = match (stage, detail.as_str()) {
                (Stage::PersistAdmission, granular::ELECTIVE_CAPACITY) =>
                    Some(AdmissionObservation { check: "persist_admission", reason: "elective_capacity" }),
                (Stage::PersistAdmission, granular::KEY_PACKAGE_SLOT_CAPACITY) =>
                    Some(AdmissionObservation { check: "persist_admission", reason: "reserved_key_package_slot" }),
                _ => None,
            };
            Self { stage, detail, admission_observation, native_refusal_reason: None, mwg5_refusal_progress: false }
        }
    }

    fn observed(error: marmot_worker_runtime::SessionError) -> Self {
        let (check, reason) = error.admission_observation();
        Self {
            stage: Stage::Admit,
            detail: error.to_string(),
            admission_observation: Some(AdmissionObservation { check, reason }),
            native_refusal_reason: error.native_refusal_reason(),
            mwg5_refusal_progress: error.mwg5_refusal_progress(),
        }
    }

    fn classified(&self) -> Failure {
        let (code, retryable, admission) = match self.detail.as_str() {
            "account is not initialized" => (Code::AccountUninitialized, false, Admission::NotAttempted),
            "sender identity mismatch" | "sender_identity_mismatch" | "active conversation changed"
                | "project identity mismatch" => (Code::ConversationIdentityMismatch, false, Admission::NotAttempted),
            "recipient identity mismatch" | "recipient is not a current group member"
                | "group contains a member outside the authorized set" =>
                    (Code::RecipientAuthorizationFailed, false, Admission::NotAttempted),
            "groupIdHex is required" | "engine: unknown group" | "group id is missing"
                | "scoped conversation establishment is unavailable" =>
                (Code::ConversationUnavailable, false, Admission::NotAttempted),
            "storage: storage document is corrupt" | "epoch floor metadata is corrupt"
                | "account row is malformed" | "account snapshot is missing from existing history" | "granular account integrity check failed" =>
                    (Code::SnapshotIntegrityFailed, false, Admission::Unknown),
            "account history integrity check failed" | "legacy operation history requires recovery"
                | "history bucket commitment mismatch" | "malformed history bucket"
                | "history bucket is malformed" | "history bucket missing or uncommitted"
                | "historical operation index is incomplete or corrupt" | "corrupted historical record"
                | "historical record is bound to another operation"
                | "backend failure: corrupted historical record" =>
                (Code::HistoricalIndexIntegrityFailed, false, Admission::Unknown),
            "storage: storage capacity exhausted" | "history capacity exhausted" | "storage capacity exhausted"
                | "granular protocol capacity exhausted"
                | "sealed account capacity exhausted"
                | "storage: backend failure: publication journal exceeded its bound" =>
                    (Code::StorageCapacityExhausted, false, Admission::Unknown),
            granular::ELECTIVE_CAPACITY | granular::KEY_PACKAGE_SLOT_CAPACITY =>
                (Code::StorageCapacityExhausted, true, Admission::NotAttempted),
            "group epoch is unsettled" => (Code::EpochUnsettled, true, Admission::NotAttempted),
            "group epoch changed before encryption" => (Code::EpochChanged, true, Admission::NotAttempted),
            "group epoch requires repair" | "refusing to persist an earlier MLS epoch" =>
                (Code::EpochRepairRequired, false, Admission::Unknown),
            "operationId is required" | "operation id is invalid" | "alert text is too large" =>
                (Code::InvalidRequest, false, Admission::NotAttempted),
            _ => match self.stage {
                Stage::OpenAccount => (Code::AccountUnavailable, true, Admission::Unknown),
                Stage::Admit => (Code::AdmissionRejected, true, Admission::Unknown),
                Stage::PublishMessage => (Code::AdmissionUncertain, true, Admission::Admitted),
                Stage::Invoke => (Code::InvocationFailed, true, Admission::Unknown),
                _ => (Code::AdmissionUncertain, true, Admission::Unknown),
            },
        };
        Failure::new(code, self.stage, retryable, admission)
    }
}

impl From<String> for GateFailure {
    fn from(detail: String) -> Self {
        Self { stage: Stage::Admit, detail, admission_observation: None, native_refusal_reason: None, mwg5_refusal_progress: false }
    }
}

impl From<&str> for GateFailure {
    fn from(detail: &str) -> Self {
        detail.to_owned().into()
    }
}

fn failure_response(project: &str, operation: Option<&str>, status: u16, failure: Failure) -> Result<Response> {
    observed_failure_response(project, operation, status, failure, None, None)
}

fn observed_failure_response(
    project: &str, operation: Option<&str>, status: u16, failure: Failure,
    admission: Option<AdmissionObservation>,
    native_refusal_reason: Option<&'static str>,
) -> Result<Response> {
    let mut response = json!({"ok": false, "projectId": project, "operationId": operation, "failure": failure});
    let mut log = json!({
        "event": "marmot_authority_failure", "projectId": project, "operationId": operation,
        "failure": failure.with_status(status), "observedAt": marmot_worker_runtime::clock::unix_ms()
    });
    if let Some(admission) = admission {
        response["admissionObservation"] = json!(admission);
        log["admissionObservation"] = json!(admission);
    }
    if let Some(reason) = native_refusal_reason {
        log["nativeRefusalReason"] = json!(reason);
    }
    console_log!("{}", log);
    Ok(Response::from_json(&response)?.with_status(status))
}

struct Pull {
    relays: Vec<String>,
    filters: Vec<Value>,
    sync_pages: Vec<SyncPlan>,
    purpose: String,
    operation_id: String,
    fault: Option<String>,
    conversation: ConversationConfig,
    migration_source: Option<String>,
}

struct Publish {
    operation_id: String,
    relays: Vec<String>,
    event: Value,
    kind: PublishKind,
}

enum PublishKind {
    Message,
    Push,
}

#[derive(Deserialize)]
struct Command {
    op: String,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(rename = "projectId", default)]
    project_id_camel: Option<String>,
    #[serde(default)]
    operation_id: Option<String>,
    #[serde(rename = "operationId", default)]
    operation_id_camel: Option<String>,
    #[serde(default)]
    recipient: Option<String>,
    #[serde(default, rename = "extraRecipients", alias = "extra_recipients")]
    extra_recipients: Vec<String>,
    #[serde(rename = "senderSecretHex", default)]
    sender_secret_hex: Option<String>,
    #[serde(default, rename = "senderPubkey")]
    sender_pubkey: Option<String>,
    #[serde(default, rename = "generateTestIdentity")]
    generate_test_identity: bool,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    conversation: ConversationConfig,
    #[serde(default)]
    group_id_hex: Option<String>,
    #[serde(rename = "groupIdHex", default)]
    group_id_hex_camel: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    relays: Vec<String>,
    #[serde(default)]
    members: Vec<MemberPackage>,
    #[serde(default)]
    roster: Vec<String>,
    #[serde(default)]
    message: Option<Value>,
    #[serde(default)]
    welcome: Option<Value>,
    #[serde(default)]
    publish: bool,
    #[serde(default)]
    accepted: Option<bool>,
    #[serde(default)]
    fault: Option<String>,
    #[serde(rename = "serverPubkeyHex", default)]
    server_pubkey_hex: Option<String>,
    #[serde(rename = "encryptedTokenHex", default)]
    encrypted_token_hex: Option<String>,
}

#[derive(Deserialize)]
struct MemberPackage {
    #[serde(rename = "bytesHex", alias = "bytes_hex")]
    bytes_hex: String,
    #[serde(default, rename = "protocolProfile", alias = "protocol_profile")]
    protocol_profile: Option<String>,
    #[serde(default, rename = "eventIdHex", alias = "event_id_hex")]
    event_id_hex: Option<String>,
}

struct Row {
    revision: i64,
    writer: String,
    account_hex: String,
    floors: String,
    sealed: Vec<u8>,
}

#[derive(Clone)]
struct AccountSql {
    sql: SqlStorage,
    raw_storage: JsValue,
    in_flight_publications: Rc<RefCell<HashMap<String, usize>>>,
    compact_settled_chat_projects: Vec<String>,
    retire_mwg5_source_projects: Vec<String>,
    #[cfg(mdk_selected_queries)]
    native_replays: Rc<RefCell<HashMap<String, marmot_worker_runtime::ReplayContinuation>>>,
}

struct InFlightPublication<'a> {
    publications: &'a RefCell<HashMap<String, usize>>,
    operation: &'a str,
}

impl Drop for InFlightPublication<'_> {
    fn drop(&mut self) {
        let mut publications = self.publications.borrow_mut();
        let count = publications.get_mut(self.operation).expect("registered publication");
        *count -= 1;
        if *count == 0 {
            publications.remove(self.operation);
        }
    }
}

impl Deref for AccountSql {
    type Target = SqlStorage;

    fn deref(&self) -> &SqlStorage {
        &self.sql
    }
}

impl AccountSql {
    fn track_publication<'a>(&'a self, operation: &'a str) -> InFlightPublication<'a> {
        *self.in_flight_publications.borrow_mut().entry(operation.to_owned()).or_default() += 1;
        InFlightPublication { publications: &self.in_flight_publications, operation }
    }

    fn publication_in_flight(&self, operation: &str) -> bool {
        self.in_flight_publications.borrow().contains_key(operation)
    }

    fn protect_in_flight_publications(&self, session: &Session) -> std::result::Result<(), String> {
        session.storage().protect_in_flight_publications(
            self.in_flight_publications.borrow().keys().cloned(),
        ).map_err(|error| error.to_string())
    }

    fn database_bytes(&self) -> std::result::Result<u64, String> {
        // workers-rs converts databaseSize to usize, which saturates at 4 GiB
        // in WASM. The platform SQLite quota can exceed that envelope.
        let bytes = js_sys::Reflect::get(&self.raw_storage, &JsValue::from_str("sql"))
            .and_then(|sql| js_sys::Reflect::get(&sql, &JsValue::from_str("databaseSize")))
            .ok().and_then(|result| result.as_f64())
            .filter(|bytes| (0.0..=9_007_199_254_740_991.0).contains(bytes) && bytes.fract() == 0.0)
            .ok_or("SQLite database size is unavailable")?;
        Ok(bytes as u64)
    }

    fn transaction<T>(&self, action: impl FnOnce() -> std::result::Result<T, String>) -> std::result::Result<T, String> {
        // workers-rs exposes the underlying context but does not bind transactionSync.
        let method = js_sys::Reflect::get(&self.raw_storage, &JsValue::from_str("transactionSync"))
            .and_then(|value| value.dyn_into::<js_sys::Function>())
            .map_err(|_| "synchronous SQLite transaction is unavailable")?;
        let mut output = None;
        let mut action = Some(action);
        {
            let mut callback = || action.take()
                .ok_or_else(|| JsValue::from_str("SQLite transaction callback ran twice"))?()
                .map(|result| output = Some(result))
                .map_err(|error| JsValue::from_str(&error));
            let closure = ScopedClosure::<dyn FnMut() -> std::result::Result<(), JsValue>>::borrow_mut_assert_unwind_safe(&mut callback);
            method.call1(&self.raw_storage, closure.as_ref())
                .map_err(|error| error.as_string().or_else(|| {
                    js_sys::Reflect::get(&error, &JsValue::from_str("message")).ok()?.as_string()
                }).unwrap_or_else(|| "SQLite transaction failed".into()))?;
        }
        output.ok_or_else(|| "SQLite transaction callback did not run".into())
    }
}

fn maintenance_projects(env: &Env, variable: &str) -> Vec<String> {
    env.var(variable)
        .map(|value| value.to_string())
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|value| valid_name(value))
        .map(str::to_owned)
        .collect()
}

impl DurableObject for MarmotSender {
    fn new(state: State, env: Env) -> Self {
        let sql = AccountSql {
            sql: state.storage().sql(),
            raw_storage: state.as_raw().storage().expect("Durable Object storage").into(),
            in_flight_publications: Rc::default(),
            compact_settled_chat_projects: maintenance_projects(&env, "MARMOT_COMPACT_SETTLED_CHAT_PROJECTS"),
            retire_mwg5_source_projects: maintenance_projects(&env, "MARMOT_RETIRE_MWG5_SOURCE_PROJECTS"),
            #[cfg(mdk_selected_queries)]
            native_replays: Rc::default(),
        };
        sql.exec(
            "CREATE TABLE IF NOT EXISTS marmot_account (
                id TEXT PRIMARY KEY,
                revision INTEGER NOT NULL,
                writer TEXT NOT NULL,
                account_hex TEXT NOT NULL,
                floors TEXT NOT NULL,
                sealed BLOB NOT NULL
            )",
            None,
        )
        .expect("create marmot_account");
        sql.exec(
            "CREATE TABLE IF NOT EXISTS marmot_operation (
                alert_id TEXT PRIMARY KEY,
                record TEXT NOT NULL
            )",
            None,
        )
        .expect("create marmot_operation");
        sql.exec(
            "CREATE TABLE IF NOT EXISTS marmot_history_bucket (
                bucket INTEGER PRIMARY KEY,
                entries TEXT NOT NULL
            )",
            None,
        )
        .expect("create marmot_history_bucket");
        // An unavailable telemetry sidecar must not prevent account reads.
        let _ = sql.exec(
            "CREATE TABLE IF NOT EXISTS marmot_write_observation (
                id TEXT PRIMARY KEY,
                revision INTEGER NOT NULL,
                committed_at_ms INTEGER NOT NULL
            )",
            None,
        );
        let storage_key = env
            .secret("MARMOT_STORAGE_KEY")
            .ok()
            .and_then(|secret| parse_key(&secret.to_string()));
        let operator_token = env
            .secret("MARMOT_OPERATOR_TOKEN")
            .map(|secret| secret.to_string())
            .unwrap_or_default();
        let allow_loopback = !cfg!(marmot_compatible_reader) && env
            .var("MARMOT_ALLOW_LOOPBACK")
            .map(|value| value.to_string() == "1")
            .unwrap_or(false);
        let activation = activation::Activation::load(&env);
        Self {
            state, sql, storage_key, operator_token, allow_loopback, activation,
        }
    }

    async fn fetch(&self, mut req: Request) -> Result<Response> {
        let url = req.url()?;
        let project = query_value(&url, "sender").filter(|name| valid_name(name)).unwrap_or_default();
        if url.scheme() == "http" && !(self.allow_loopback && is_loopback_host(&url)) {
            return failure_response(&project, None, 403, Failure::new(Code::InvalidRequest, Stage::Request, false, Admission::NotAttempted));
        }
        if !authorized(req.headers().get("authorization")?, &self.operator_token) {
            return failure_response(&project, None, 401, Failure::new(Code::InternalAuthenticationRejected, Stage::Authenticate, false, Admission::NotAttempted));
        }
        let Some(storage_key) = self.storage_key else {
            return failure_response(&project, None, 503, Failure::new(Code::AccountUnavailable, Stage::OpenAccount, false, Admission::Unknown));
        };
        let invalid = |status| failure_response(&project, None, status, Failure::new(Code::InvalidRequest, Stage::Request, false, Admission::NotAttempted));
        if project.is_empty() {
            return invalid(400);
        }
        if let Some(length) = req.headers().get("content-length")? {
            if length.parse::<usize>().unwrap_or(usize::MAX) > MAX_BODY {
                return invalid(413);
            }
        }
        let bytes = match read_limited(&mut req).await {
            Ok(bytes) => bytes,
            Err(error) if error.to_string().contains("too large") => {
                return invalid(413);
            }
            Err(_) => return invalid(400),
        };
        if url.path() == "/marmot/persistence-activation" {
            let Some(activation) = &self.activation else {
                return invalid(404);
            };
            if req.method() != Method::Post || url.scheme() != "https"
                || !authorized(req.headers().get("x-watchdog-persistence-authorization")?, &activation.token)
            {
                return invalid(403);
            }
            let activation = activation.clone();
            let sql = self.sql.clone();
            return self.state.block_concurrency_while(async move {
                match activation.run(&sql, storage_key, &project, &bytes) {
                    Ok(result) => Response::from_json(&result),
                    Err(code) => Ok(Response::from_json(&json!({"ok":false,"error":code}))?.with_status(409)),
                }
            }).await;
        }
        let Ok(command) = serde_json::from_slice::<Command>(&bytes) else {
            return invalid(400);
        };
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref());
        if operation.is_some_and(|id| !valid_name(id)) {
            return invalid(400);
        }
        let operation = operation.map(str::to_owned);
        let legacy_fixture = self.allow_loopback && is_loopback_host(&url);
        if command.op.starts_with("phase2a_") && !legacy_fixture { return invalid(403); }
        let result = self.process_command(&project, storage_key, command, legacy_fixture).await;
        match result {
            Ok(response) => Ok(response),
            Err(error) if legacy_fixture => Err(error),
            Err(_) => failure_response(&project, operation.as_deref(), 500, Failure::new(Code::InvocationFailed, Stage::Invoke, true, Admission::Unknown)),
        }
    }
}

async fn apply_projection(
    state: &State,
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    allow_loopback: bool,
    mut response: Value,
) -> Result<Response> {
    let publication = response.get("publicationOperationId").map(Value::as_str)
        .unwrap_or_else(|| response["operationId"].as_str());
    if let Some(operation_id) = publication.map(str::to_owned) {
        let sql_view = sql.clone();
        let project_view = project.to_owned();
        let operation_view = operation_id.clone();
        let projected = state
            .block_concurrency_while(async move {
                Ok(project_stored(&sql_view, storage_key, &project_view, &operation_view, allow_loopback))
            })
            .await?;
        match projected {
            Ok(projected) => overlay_projection(&mut response, projected),
            Err(error) => {
                let failure = GateFailure::at(Stage::VerifyHistory)(error).classified();
                if matches!(failure.code, Code::SnapshotIntegrityFailed | Code::HistoricalIndexIntegrityFailed) {
                    return failure_response(project, Some(&operation_id), 400, failure);
                }
            }
        }
    }
    if let Some(map) = response.as_object_mut() {
        map.remove("publicationRelays");
        map.remove("publicationOperationId");
        if !allow_loopback {
            map.remove("welcomes");
            map.remove("message");
            map.remove("trigger");
        }
    }
    Response::from_json(&response)
}

fn project_stored(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    operation_id: &str,
    allow_loopback: bool,
) -> std::result::Result<Value, String> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    if let Some((view, _)) = granular::project(sql, storage_key, project, &row, operation_id, allow_loopback)? { return Ok(view); }
    let session = open_committed(sql, storage_key, project, &row)?;
    consult_operation(sql, &session, project, &storage_key, operation_id)?;
    session
        .project_operation(operation_id)
        .map_err(|error| error.to_string())
}

fn overlay_projection(response: &mut Value, projected: Value) {
    let Some(map) = response.as_object_mut() else {
        return;
    };
    let Some(projected) = projected.as_object() else {
        return;
    };
    for key in [
        "ok",
        "messagePhase",
        "messageState",
        "pushPhase",
        "pushState",
        "pushEventId",
        "messageEventId",
        "disposition",
        "settled",
        "retryAfterMs",
        "retryAtMs",
        "reconcileAfterMs",
        "error",
        "failure",
        "evidence",
        "phoneDelivery",
        "pushRetryable",
        "projectId",
        "targets",
        "triggers",
        "targetEvidenceOmitted",
        "messageAttempts",
        "messagePublicationAttempts",
        "messageReconcileAttempts",
        "unknownAttempts",
        "tokenWaitAttempts",
        "pushPublicationAttempts",
        "unobservableAttempts",
        "pushAttempts",
        "operationAgeMs",
        "startedAtMs",
        "updatedAtMs",
        "resubmittable",
    ] {
        if key == "evidence" && projected[key] == "not_observed" {
            continue;
        }
        if let Some(value) = projected.get(key) {
            map.insert(key.to_owned(), value.clone());
        }
    }
}

async fn execute(
    sql: &AccountSql,
    storage_key: [u8; 32],
    allow_loopback: bool,
    project: &str,
    command: Command,
) -> std::result::Result<Gate, GateFailure> {
    if command.project_id.as_deref().or(command.project_id_camel.as_deref())
        .is_some_and(|identity| identity != project)
    {
        return Err(GateFailure::at(Stage::Request)("project identity mismatch".into()));
    }
    if command.fault.is_some() && !allow_loopback {
        return Err("fault injection is test-only".into());
    }
    if command.op == "phase2a_storage_envelope" {
        if !allow_loopback || project != "phase2b-attempts" {
            return Err("diagnostic commands are test-only".into());
        }
        let bytes = command.message.as_ref().and_then(|value| value["bytes"].as_u64())
            .ok_or("row size is required")?;
        if !matches!(bytes, 1_900_000 | 7_900_000 | 8_500_000) {
            return Err("qualification row size is not allowed".into());
        }
        let revision = load_account_row(sql, false)?.ok_or("account is not initialized")?.revision;
        let result: std::result::Result<(), String> = sql.transaction(|| {
            sql.exec("CREATE TABLE probe_row_envelope (value BLOB)", None)
                .map_err(|error| error.to_string())?;
            sql.exec("INSERT INTO probe_row_envelope VALUES (zeroblob(?))", vec![(bytes as i64).into()])
                .map_err(|error| error.to_string())?;
            Err("probe rollback".into())
        });
        let preserved = !sql.exec("SELECT 1 FROM sqlite_schema WHERE name='probe_row_envelope'", None)
            .map_err(|error| error.to_string())?.raw().next().is_some()
            && load_account_row(sql, false)?.is_some_and(|row| row.revision == revision);
        let provider_limit = result.as_ref().err().is_some_and(|error| {
            error.contains("SQLITE_TOOBIG") || error.contains("string or blob too big")
                || error.contains("maximum length")
        });
        return Ok(response_gate(json!({
            "bytes":bytes, "accepted":result.err().as_deref() == Some("probe rollback"),
            "providerLimit":provider_limit, "authorityPreserved":preserved
        })));
    }
    if matches!(command.op.as_str(), "phase2a_push_preparation" | "phase2a_live_projection") {
        if !allow_loopback || project != "phase2b-attempts" {
            return Err("diagnostic commands are test-only".into());
        }
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref()).ok_or("operationId is required")?;
        if command.op == "phase2a_live_projection" {
            let row = load(sql)?.ok_or("account is not initialized")?;
            let (projection, trace) = granular::project(sql, storage_key, project, &row, operation, allow_loopback)?
                .ok_or("granular projection is required")?;
            return Ok(response_gate(json!({"projection":projection, "trace":trace})));
        }
        let work = prepare_push(sql, storage_key, project, operation, allow_loopback, command.text.as_deref() == Some("rediscovery")).await?;
        return Ok(response_gate(json!({"events":work.jobs.into_iter().map(|(event, _)| event).collect::<Vec<_>>(),
            "trace":work.trace, "phase":work.phase, "discover":work.discover})));
    }
    if command.op == "phase2a_attempt_batch" {
        let preflight_fixture = project == "workerdtest"
            && command.message.as_ref().and_then(|value| value["destinationBytes"].as_u64()) == Some(17_000);
        if !allow_loopback || (project != "phase2b-attempts" && !preflight_fixture) {
            return Err("diagnostic commands are test-only".into());
        }
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref()).ok_or("operationId is required")?;
        let payload = command.message.as_ref().ok_or("receipt is required")?;
        let first = payload["first"].as_u64().ok_or("invalid attempt range")?;
        let amount = payload["amount"].as_u64().ok_or("invalid attempt range")?;
        if !(1..=64).contains(&amount) || first.saturating_add(amount) > 16_384 {
            return Err("invalid attempt range".into());
        }
        let event = payload["eventId"].as_str().ok_or("event ID is required")?;
        let row = load(sql)?.ok_or("account is not initialized")?;
        let destination = format!("wss://qualification-relay.example/{}", "a".repeat(if preflight_fixture { 17_000 } else { 180 }));
        let append = |record: &mut marmot_worker_runtime::PreparedPublication| -> std::result::Result<Value, String> {
            use marmot_worker_runtime::{apply_message_receipt, apply_network_attempt, AttemptStart};
            if record.operation_kind != "chat" || !marmot_worker_runtime::event_matches_publication(record, event) {
                return Err("qualification requires a prepared chat".into());
            }
            for index in first..first + amount {
                let id = format!("attempt-{index:024}");
                if apply_network_attempt(record, "message", &id, event, &destination) != AttemptStart::Recorded {
                    return Err("fixture attempt was already recorded".into());
                }
                apply_message_receipt(record, "completion_unknown", event, &destination, &id, "publication_timeout")
                    .map_err(|error| error.to_string())?;
            }
            let bytes = serde_json::to_vec(&record.publications).map_err(|error| error.to_string())?.len();
            Ok(json!({"attempts": record.publications.len(), "plainEvidenceBytes": bytes}))
        };
        if !granular::format(&row)? {
            if command.fault.is_some() {
                return Err("qualification rollback requires granular receipt mutation".into());
            }
            let session = open_committed(sql, storage_key, project, &row)?;
            let mut record = session.storage().publication(operation).map_err(|error| error.to_string())?
                .ok_or("qualification requires a prepared chat")?;
            let evidence = append(&mut record)?;
            session.storage().put_publication(record).map_err(|error| error.to_string())?;
            persist_session(sql, storage_key, project, &session, row.revision as u64)?;
            return Ok(response_gate(json!({"evidence":evidence})));
        }
        let result = granular::mutate(sql, storage_key, project, &row, operation, |record| {
            append(record).map(granular::Mutation::Receipt)
        }, command.fault.as_deref())?.ok_or("qualification requires granular receipt mutation")?;
        return Ok(response_gate(json!({"evidence":result.0,"trace":result.1})));
    }
    if matches!(command.op.as_str(), "phase2a_bounded_attempt" | "phase2a_attempt_index_integrity" | "phase2a_push_index_integrity") {
        if !allow_loopback || project != "phase2b-attempts" {
            return Err("diagnostic commands are test-only".into());
        }
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref()).ok_or("operationId is required")?;
        let payload = command.message.as_ref().ok_or("receipt is required")?;
        let row = load(sql)?.ok_or("account is not initialized")?;
        if command.op == "phase2a_push_index_integrity" {
            let present = payload["eventId"].as_str().ok_or("event identity is required")?;
            let absent = payload["absentId"].as_str().ok_or("absent identity is required")?;
            return Ok(response_gate(granular::qualify_push_index(sql, storage_key, project, &row, operation, present, absent)?));
        }
        let attempt = payload["attemptId"].as_str().ok_or("attempt identity is required")?;
        if command.op == "phase2a_attempt_index_integrity" {
            let absent = payload["absentId"].as_str().ok_or("absent identity is required")?;
            return Ok(response_gate(granular::qualify_attempt_index(sql, storage_key, project, &row, operation, attempt, absent)?));
        }
        let event = payload["eventId"].as_str().ok_or("event ID is required")?;
        let (granular::AttemptMutationResult::Start(started), trace) = granular::mutate_attempt(
            sql, storage_key, project, &row, operation,
            AttemptIdentity { event, id: attempt, destination: "ws://127.0.0.1:8556" },
            granular::AttemptMutation::Start, payload["role"] == "push", command.fault.as_deref(), allow_loopback,
        ).await?.ok_or("bounded attempt path is unavailable")? else { return Err("unexpected attempt result".into()); };
        return Ok(response_gate(json!({"started":started,"trace":trace})));
    }
    if matches!(command.op.as_str(), "settle_due" | "phase2a_settle_due" | "phase2a_settlement_evidence") {
        let row = load(sql)?.ok_or("account is not initialized")?;
        if command.op != "settle_due" && !allow_loopback {
            return Err("diagnostic commands are test-only".into());
        }
        if command.op == "phase2a_settlement_evidence" {
            let id = command.operation_id_camel.as_deref().ok_or("operationId is required")?;
            return Ok(response_gate(granular::settled_preparation(sql, storage_key, project, &row, id)?));
        }
        let now = if command.op == "phase2a_settle_due" {
            command.message.as_ref().and_then(|value| value["nowMs"].as_u64()).ok_or("synthetic time is required")?
        } else {
            if command.fault.is_some() {
                return Err("fault injection is test-only".into());
            }
            marmot_worker_runtime::clock::unix_ms()
        };
        return Ok(response_gate(granular::settle_due(sql, storage_key, project, &row, &command, now, command.fault.as_deref(), allow_loopback)?));
    }
    if command.op == "phase2a_retirement_commit" {
        if !allow_loopback || project != "phase2b-history-scale" {
            return Err("diagnostic commands are test-only".into());
        }
        let input = command.message.as_ref().ok_or("retirement fixture is required")?;
        let field = |key| input.get(key).and_then(Value::as_str).ok_or("retirement fixture field is required");
        let operation = field("operation")?;
        let row = load(sql)?.ok_or("account is not initialized")?;
        if !row.sealed.starts_with(b"MWG4") {
            return Err("indexed history qualification is required".into());
        }
        let session = open_committed(sql, storage_key, project, &row)?;
        for (outcome, id) in [("rejected", "prior-attempt"), ("relay_accepted", "final-attempt")] {
            session.note_message_outcome(operation, outcome, field("event")?, "fixture-relay", id, "relay_rejected")
                .await.map_err(|error| error.to_string())?;
        }
        session.storage().expire_operation_push(operation, marmot_worker_runtime::clock::unix_ms())
            .map_err(|error| error.to_string())?;
        session.begin_network_attempt(field("protected")?, "message", &format!("later-{operation}"), field("protectedEvent")?, "fixture-relay")
            .map_err(|error| error.to_string())?;
        if session.storage().tombstone(operation).map_err(|error| error.to_string())?.is_none() {
            return Err("fixture did not retire the settled publication".into());
        }
        let trace = commit_account_traced(sql, storage_key, project, &session, Some(row.revision as u64), command.fault.as_deref())?;
        return Ok(response_gate(json!({"trace":trace})));
    }
    if command.op == "phase3_retained_rehearsal" {
        if !allow_loopback {
            return Err("diagnostic commands are test-only".into());
        }
        let rehearsed = granular::retained_rehearsal(sql, storage_key, project, &command).await?;
        return Ok(response_gate(rehearsed));
    }
    if matches!(command.op.as_str(), "phase2a_migration" | "phase2a_receipt" | "phase2a_integrity" | "phase2a_history") {
        if !allow_loopback { return Err("diagnostic commands are test-only".into()); }
        if command.op == "phase2a_history" {
            return Ok(response_gate(granular::convert_history(sql, storage_key, project, command.text.as_deref().unwrap_or(""), command.fault.as_deref(), command.message.as_ref(), None)?));
        }
        if command.op == "phase2a_migration" {
            return Ok(response_gate(granular::migrate(sql, storage_key, project, command.text.as_deref().unwrap_or(""), None)?));
        }
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref()).ok_or("operationId is required")?;
        if command.op == "phase2a_integrity" {
            return Ok(response_gate(granular::qualify_corruption(sql, storage_key, project, operation)?));
        }
        let receipt = command.message.as_ref().ok_or("receipt is required")?;
        let value = |key| receipt.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        let result = relay::RelayPublication { event_id: value("eventId"), attempt_id: value("attemptId"),
            outcome: value("outcome"), relay: value("relay"), reason: value("reason"), retryable: true, started_ms: 0, finished_ms: 0 };
        let (phase, trace) = acknowledge_inner(sql, storage_key, project, operation, &value("role"), result, command.fault.as_deref(), allow_loopback).await?;
        return Ok(response_gate(json!({"phase": phase, "trace": trace})));
    }
    if command.op == "status" {
        return Ok(Gate {
            response: status(sql, storage_key, project, &command)?,
            publish: None,
            pull: None,
            hide: false,
            follow_push: false,
        });
    }
    #[cfg(mdk_selected_queries)]
    if command.op == "recover_replay" {
        if command.fault.is_some() {
            return Err("fault injection is test-only".into());
        }
        let row = load(sql)?.ok_or("account is not initialized")?;
        if granular::retained_runtime(&row, allow_loopback) {
            let recovery = granular::recover(sql, storage_key, project, &row, &command).await?;
            return Ok(response_gate(json!({"projectId":project,"recovery":recovery})));
        }
        return Err("recovery format is inactive".into());
    }
    #[cfg(mdk_selected_queries)]
    if matches!(command.op.as_str(), "pending_rejoins" | "confirm_rejoin") {
        let row = load(sql)?.ok_or("account is not initialized")?;
        if !granular::retained_runtime(&row, allow_loopback) {
            return Err("rejoin format is inactive".into());
        }
        return Ok(response_gate(granular::rejoin(sql, storage_key, project, &row, &command).await?));
    }
    if command.op == "sync" {
        return sync_plan(sql, storage_key, allow_loopback, project, &command)
            .map_err(GateFailure::at(Stage::OpenAccount));
    }
    if matches!(command.op.as_str(), "establish" | "migrate_prepare") {
        return establish_plan(sql, storage_key, allow_loopback, project, &command).await
            .map_err(GateFailure::at(Stage::AuthorizeConversation));
    }
    if command.op == "cas_self_test" {
        if !allow_loopback {
            return Err("diagnostic commands are test-only".into());
        }
        return Ok(Gate {
            response: cas_self_test(sql)?,
            publish: None,
            pull: None,
            hide: false,
            follow_push: false,
        });
    }
    if command.op == "stale_write" {
        if !allow_loopback {
            return Err("diagnostic commands are test-only".into());
        }
        return Ok(Gate {
            response: stale_write(sql)?,
            publish: None,
            pull: None,
            hide: false,
            follow_push: false,
        });
    }
    let loaded = load(sql).map_err(GateFailure::at(Stage::OpenAccount))?;
    command.conversation.validate()?;
    let fault = command.fault.clone();
    #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
    if matches!(command.op.as_str(), "onboard" | "init") && !command.publish {
        if let Some(row) = loaded.as_ref().filter(|row| granular::retained_runtime(row, allow_loopback)) {
            let scope = granular::ScopedAccount::open_operational(sql, storage_key, project, row, allow_loopback)
                .map_err(GateFailure::at(Stage::OpenAccount))?.ok_or("scoped account unavailable")?;
            return scope.onboard_retained(&command, allow_loopback).await;
        }
    }
    if let Some(row) = &loaded {
        if granular::is_outcomes(row) {
            if let Some(secret) = command.sender_secret_hex.as_deref() {
                let imported = Session::import(parse_secret(secret)?).map_err(|error| error.to_string())?;
                if imported.public_key_hex() != row.account_hex {
                    return Err("sender_identity_mismatch".into());
                }
            }
        }
    }
    let imports_existing = command.sender_secret_hex.is_none()
        || loaded.as_ref().is_some_and(granular::is_outcomes);
    if command.op == "readiness" && imports_existing {
        if let Some(row) = &loaded {
            if let Some(body) = granular::readiness(sql, storage_key, project, row, &command, allow_loopback)
                .map_err(GateFailure::at(Stage::OpenAccount))? {
                return Ok(response_gate(body));
            }
        }
    }
    let incoming = command.op == "ingest" && !command.publish
        && command.operation_id.is_none() && command.operation_id_camel.is_none();
    #[cfg(mdk_selected_queries)]
    if incoming && imports_existing {
        if let Some(row) = loaded.as_ref().filter(|row| granular::retained_runtime(row, allow_loopback)) {
            return Ok(response_gate(granular::ingest_direct(sql, storage_key, project, row, &command)?));
        }
    }
    let protocol_only = matches!(command.op.as_str(), "join_welcome" | "init" | "onboard") && !command.publish;
    if (incoming || (protocol_only && loaded.as_ref().is_some_and(granular::is_outcomes)))
        && imports_existing {
        if let Some(row) = &loaded {
            if let Some(mut scope) = granular::ScopedAccount::open(sql, storage_key, project, row)
                .map_err(GateFailure::at(Stage::OpenAccount))? {
                let session = scope.protocol().map_err(GateFailure::at(Stage::OpenAccount))?;
                if let Some(operation) = command.operation_id.as_deref().or(command.operation_id_camel.as_deref()) {
                    consult_operation(sql, &session, project, &storage_key, operation).map_err(GateFailure::at(Stage::VerifyHistory))?;
                }
                verify_configured_identity(&session, &command).map_err(GateFailure::at(Stage::AuthorizeConversation))?;
                let result = dispatch(&session, project, allow_loopback, &command).await?;
                if fault.as_deref() == Some("before_store") {
                    return Err("crash_injected:before_store".into());
                }
                scope.commit_protocol_with_fault(&session, fault.as_deref())
                    .map_err(GateFailure::at(Stage::PersistAdmission))?;
                return Ok(if fault.as_deref() == Some("after_store") {
                    Gate { response: json!({"ok":false}), publish: None, pull: None, hide: true, follow_push: false }
                } else {
                    response_gate(result)
                });
            }
        }
    }
    if matches!(command.op.as_str(), "reconcile" | "inspect_operation") {
        if let Some(row) = &loaded {
            if let Some(gate) = granular::reconcile_operation(sql, storage_key, project, row, &command, allow_loopback)? {
                return Ok(gate);
            }
        }
    }
    if matches!(command.op.as_str(), "send" | "deliver" | "self_update" | "key_package" | "maintain")
        && imports_existing
    {
        if let Some(row) = &loaded {
            if let Some(scope) = granular::ScopedAccount::open_operational(sql, storage_key, project, row, allow_loopback)
                .map_err(GateFailure::at(Stage::OpenAccount))? {
                if scope.supports_scoped_publications() {
                    return scope.prepare_publication(&command, allow_loopback).await;
                }
            }
        }
    }
    let roster = matches!(command.op.as_str(), "roster_prepare" | "roster_test" | "roster_commit" | "roster_cancel");
    let migration_control = matches!(command.op.as_str(), "migrate_test" | "migrate_commit" | "migrate_cancel");
    let create_group = command.op == "create_group";
    let stored_publication = command.op == "publication" && !allow_loopback;
    if (roster || migration_control || create_group || stored_publication) && imports_existing {
        if let Some(row) = &loaded {
            let scope = if migration_control || stored_publication || roster {
                granular::ScopedAccount::open_operational(sql, storage_key, project, row, allow_loopback)
            } else {
                granular::ScopedAccount::open(sql, storage_key, project, row)
            };
            if let Some(mut scope) = scope.map_err(GateFailure::at(Stage::OpenAccount))? {
                if scope.supports_scoped_publications() {
                    return if roster {
                        scope.roster(&command, allow_loopback).await
                    } else if migration_control {
                        scope.migration_control(&command, allow_loopback).await
                    } else if create_group {
                        scope.create_group(&command, allow_loopback).await
                    } else {
                        scope.stored_publication(&command).map(response_gate).map_err(GateFailure::at(Stage::OpenAccount))
                    };
                }
            }
        }
    }
    // A final-format production request must have an explicit evidence path.
    // The compatibility and isolated qualification routes retain the generic reader.
    if !allow_loopback && loaded.as_ref().is_some_and(granular::is_outcomes) {
        return Err("command has no scoped persistence path".into());
    }
    let session = open_session(sql, &loaded, storage_key, project, allow_loopback, &command)
        .map_err(GateFailure::at(Stage::OpenAccount))?;
    verify_configured_identity(&session, &command)
        .map_err(GateFailure::at(Stage::AuthorizeConversation))?;
    if command.op == "inspect_operation" {
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref())
            .ok_or("operationId is required")?;
        return inspect_operation(sql, &session, project, &storage_key, operation)
            .map(response_gate)
            .map_err(GateFailure::at(Stage::VerifyHistory));
    }
    if let Some(operation_id) = command
        .operation_id
        .clone()
        .or(command.operation_id_camel.clone())
    {
        consult_operation(
            sql,
            &session,
            project,
            &storage_key,
            &operation_id,
        ).map_err(GateFailure::at(Stage::VerifyHistory))?;
    }
    if matches!(command.op.as_str(), "migrate_test" | "migrate_commit" | "migrate_cancel") {
        let id = migration_id(&command)?;
        consult_operation(sql, &session, project, &storage_key, &migration_test_id(id))
            .map_err(GateFailure::at(Stage::VerifyHistory))?;
    }
    let derived_roster_operation: Option<fn(&str) -> String> = match command.op.as_str() {
        "roster_prepare" => Some(marmot_worker_runtime::roster_welcome_id),
        "roster_test" => Some(marmot_worker_runtime::roster_test_id),
        _ => None,
    };
    if let Some(derive) = derived_roster_operation {
        let id = command.operation_id.as_deref().or(command.operation_id_camel.as_deref())
            .ok_or("operationId is required")?;
        consult_operation(sql, &session, project, &storage_key, &derive(id))
            .map_err(GateFailure::at(Stage::VerifyHistory))?;
    }
    if matches!(command.op.as_str(), "key_package" | "maintain") {
        consult_operation(sql, &session, project, &storage_key, KEY_PACKAGE_OPERATION)
            .map_err(GateFailure::at(Stage::VerifyHistory))?;
        if session.storage().tombstone(KEY_PACKAGE_OPERATION)
            .map_err(|error| error.to_string())?.is_some()
        {
            consult_operation(sql, &session, project, &storage_key, KEY_PACKAGE_RECOVERY)
                .map_err(GateFailure::at(Stage::VerifyHistory))?;
        }
    }
    if matches!(command.op.as_str(), "deliver" | "send" | "reconcile" | "maintain" | "migrate_test" | "migrate_commit" | "migrate_cancel") {
        session.storage().expire_overdue_pushes(marmot_worker_runtime::clock::unix_ms(), MAX_PUSH_AGE_MS)
            .map_err(|error| error.to_string())?;
    }
    let mut body = dispatch(&session, project, allow_loopback, &command).await?;
    if command.op == "readiness" {
        body["storageCapacity"] = storage_capacity(sql, &session, loaded.as_ref())?;
    }
    if command.op == "readiness" || body["admission"] == "absent"
        || (command.op == "publication" && loaded.as_ref().is_some_and(|row| granular::is_granular(row))) {
        return Ok(Gate { response: body, publish: None, pull: None, hide: false, follow_push: false });
    }
    if fault.as_deref() == Some("before_store") {
        return Err("crash_injected:before_store".into());
    }
    remember_consistent(&session).map_err(GateFailure::at(Stage::PersistAdmission))?;
    commit_account(
        sql, storage_key, project, &session,
        loaded.as_ref().map(|row| row.revision as u64),
        fault.as_deref(),
    ).map_err(GateFailure::at(Stage::PersistAdmission))?;
    if fault.as_deref() == Some("after_store") {
        return Ok(Gate {
            response: json!({"ok": false}),
            publish: None,
            pull: None,
            hide: true,
            follow_push: false,
        });
    }
    publication_gate(&session, &command, body, allow_loopback)
}

fn publication_gate(
    session: &Session, command: &Command, mut body: Value, allow_loopback: bool,
) -> std::result::Result<Gate, GateFailure> {
    if matches!(command.op.as_str(), "roster_cancel" | "roster_commit") {
        body["publicationOperationId"] = Value::Null;
        return Ok(response_gate(body));
    }
    if command.op == "roster_prepare" {
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref())
            .ok_or("operationId is required")?;
        body["publicationOperationId"] = json!(marmot_worker_runtime::roster_welcome_id(operation));
        if !command.publish {
            return Ok(response_gate(body));
        }
        let relays = if allow_loopback && !command.relays.is_empty() {
            command.relays.clone()
        } else {
            session.binding().map_err(|error| error.to_string())?.relays
        };
        relay::validate_relays(&relays, allow_loopback)?;
        body["publicationRelays"] = json!(relays);
        return Ok(response_gate(body));
    }
    let publish = publish_job(
        || session.binding().map_err(|error| error.to_string()).map(|binding| binding.relays),
        command, &body, allow_loopback,
    ).map_err(GateFailure::at(Stage::PublishMessage))?;
    let follow_push = matches!(command.op.as_str(), "deliver" | "reconcile" | "migrate_test") && body["retired"] != true && body["operationId"].is_string();
    if matches!(command.op.as_str(), "deliver" | "reconcile" | "migrate_test") {
        if let Some(map) = body.as_object_mut() {
            map.remove("message");
            map.remove("trigger");
            map.remove("welcomes");
        }
    }
    Ok(Gate {
        response: body,
        publish,
        pull: None,
        hide: false,
        follow_push,
    })
}

fn observed_write_ms(sql: &AccountSql, revision: i64) -> Option<i64> {
    let row = sql.exec(
        "SELECT committed_at_ms FROM marmot_write_observation WHERE id = ? AND revision = ?",
        vec![ACCOUNT.into(), revision.into()],
    ).ok()?.raw().next()?.ok()?;
    sql_i64(row.first()?).ok()
}

fn history_peak(sql: &AccountSql) -> std::result::Result<usize, String> {
    // A single query visits at most 256 compact buckets in operator diagnostics.
    // Counts are advisory. Operation lookups still authenticate the bucket and record.
    let buckets = sql.exec(
        "SELECT COALESCE(MAX((SELECT COUNT(*) FROM json_each(entries))), 0) FROM marmot_history_bucket",
        vec![],
    ).map_err(|error| error.to_string())?;
    let raw = buckets.raw().next().transpose().map_err(|error| error.to_string())?
        .ok_or("history capacity unavailable")?;
    usize::try_from(sql_i64(raw.first().ok_or("history capacity unavailable")?)?)
        .map_err(|_| "history capacity is invalid".into())
 }

fn storage_capacity(sql: &AccountSql, session: &Session, row: Option<&Row>) -> std::result::Result<Value, String> {
    let peak_bucket = history_peak(sql)?;
    let counts = session.storage().capacity_usage().map_err(|error| error.to_string())?;
    let readings = counts.into_iter().chain([
        ("plainSnapshotBytes", CapacityReading::new(session.committed_plain_bytes().unwrap_or(0), MAX_DOCUMENT_BYTES)),
        ("sealedSnapshotBytes", CapacityReading::new(row.map_or(0, |row| row.sealed.len()), MAX_SEALED_ACCOUNT_BYTES)),
        ("historyRecordsPerBucket", CapacityReading::new(peak_bucket, MAX_HISTORY_BUCKET)),
    ]);
    let mut output = serde_json::Map::new();
    let mut warnings = Vec::new();
    for (name, reading) in readings {
        if reading.approaching_limit() {
            warnings.push(name);
        }
        output.insert(name.into(), json!(reading));
    }
    output.insert("warnings".into(), json!(warnings));
    output.insert("retiredOperations".into(), json!(count_operations(sql)?));
    let sampled_at_ms = marmot_worker_runtime::clock::unix_ms();
    output.insert("committedRevision".into(), json!(row.map(|row| row.revision)));
    output.insert("sampledAtMs".into(), json!(sampled_at_ms));
    output.insert("sqliteDatabaseBytes".into(), json!(sql.database_bytes()?));
    output.insert("lastAuthoritativeWriteAtMs".into(), json!(match row {
        Some(row) => observed_write_ms(sql, row.revision),
        None => None,
    }));
    output.insert("publicationDebt".into(), json!(session.storage().publication_debt(sampled_at_ms)
        .map_err(|error| error.to_string())?));
    Ok(Value::Object(output))
}

fn verify_configured_identity(session: &Session, command: &Command) -> std::result::Result<(), String> {
    if command.sender_pubkey.as_ref().is_some_and(|sender| sender != &session.public_key_hex()) {
        return Err("sender identity mismatch".into());
    }
    // Reconciliation can refer to an earlier conversation of the same sender.
    if !matches!(command.op.as_str(), "onboard" | "init" | "reconcile" | "inspect_operation") {
        let binding = session.binding().map_err(|error| error.to_string())?;
        if command.recipient.as_ref().is_some_and(|recipient| recipient != &binding.recipient_hex) {
            return Err("recipient identity mismatch".into());
        }
    }
    Ok(())
}

async fn establish_plan(
    sql: &AccountSql,
    storage_key: [u8; 32],
    allow_loopback: bool,
    project: &str,
    command: &Command,
) -> std::result::Result<Gate, String> {
    if command.fault.is_some() && !allow_loopback {
        return Err("fault injection is test-only".into());
    }
    let row = load(sql)?.ok_or("account is not initialized")?;
    #[cfg(mdk_selected_queries)]
    if granular::retained_runtime(&row, allow_loopback) {
        let mut scope = granular::ScopedAccount::open_operational(sql, storage_key, project, &row, allow_loopback)?
            .ok_or("scoped conversation establishment is unavailable")?;
        let state = scope.establishment_binding(command)?;
        if command.op == "migrate_prepare" {
            let operation = migration_id(command)?;
            if let Some(saved) = state.migrations.get(operation) {
                return Ok(response_gate(scope.resume_retained_migration(operation, saved, &state.relays, &command.conversation).await?));
            }
            if state.migrations.values().any(ConversationMigration::pending) {
                return Err("another conversation migration is pending".into());
            }
            let source = state.group_id_hex.as_deref().ok_or("no active conversation to migrate")?;
            scope.validate_retained_migration_source(source, &command.conversation).await?;
            if let Some(group) = scope.reusable_retained_conversation(&command.conversation, Some(source)).await? {
                return Ok(response_gate(scope.bind_retained_conversation(operation, &group, Some(source)).await?));
            }
            return establish_relay_plan(&state, &row.account_hex, allow_loopback, command,
                operation.to_owned(), Some(source.to_owned()));
        }
        if state.group_id_hex.is_some() {
            return Ok(response_gate(scope.recover_bound_welcome(command).await?));
        }
        let operation = command.operation_id.clone().or(command.operation_id_camel.clone())
            .unwrap_or_else(|| "establish".into());
        if let Some(group) = scope.reusable_retained_conversation(&command.conversation, None).await? {
            return Ok(response_gate(scope.bind_retained_conversation(&operation, &group, None).await?));
        }
        return establish_relay_plan(&state, &row.account_hex, allow_loopback, command, operation, None);
    }
    let mut scoped = granular::ScopedAccount::open(sql, storage_key, project, &row)?;
    let session = match scoped.as_mut() {
        Some(scope) => scope.protocol()?,
        None => open_committed(sql, storage_key, project, &row)?,
    };
    verify_configured_identity(&session, command)?;
    command.conversation.validate()?;
    let binding = session.binding().map_err(|error| error.to_string())?;
    let migration_source = if command.op == "migrate_prepare" {
        let id = migration_id(command)?;
        if let Some(saved) = binding.migrations.get(id) {
            if !saved.pending() {
                return Ok(response_gate(migration_view(id, saved)));
            }
            validate_target_profile(&session, saved, &command.conversation)?;
            let relays = if saved.welcome_relays.is_empty() { &binding.relays } else { &saved.welcome_relays };
            let response = match scoped.as_mut() {
                Some(scope) => scope.recover_welcome(&session, id, &saved.target_group, relays)?,
                None => recovery_response(&session, id, &saved.target_group, relays)?,
            };
            return Ok(response_gate(response));
        }
        if binding.migrations.values().any(ConversationMigration::pending) {
            return Err("another conversation migration is pending".into());
        }
        let source = binding.group_id_hex.as_ref().ok_or("no active conversation to migrate")?;
        if session.conversation_profile(&decode_group(Some(source.clone()))?)
            .map_err(|error| error.to_string())?.as_ref() == Some(&command.conversation)
        {
            return Err("active conversation already matches configuration".into());
        }
        Some(source.clone())
    } else {
        None
    };
    let operation = command.operation_id.clone().or(command.operation_id_camel.clone())
        .unwrap_or_else(|| "establish".into());
    if let Some(group) = binding.group_id_hex.as_ref().filter(|_| migration_source.is_none()) {
        let response = match scoped.as_mut() {
            Some(scope) => {
                let relays = if binding.welcome_relays.is_empty() { &binding.relays } else { &binding.welcome_relays };
                scope.recover_welcome(&session, &operation, group, relays)?
            },
            None => recovery_response(&session, &operation, group, &binding.welcome_relays)?,
        };
        return Ok(response_gate(response));
    }
    establish_relay_plan(&binding, &session.public_key_hex(), allow_loopback, command, operation, migration_source)
}

fn establish_relay_plan(
    binding: &marmot_worker_runtime::AccountBinding, account: &str, allow_loopback: bool,
    command: &Command, operation: String, migration_source: Option<String>,
) -> std::result::Result<Gate, String> {
    let relays = if allow_loopback && !command.relays.is_empty() {
        command.relays.clone()
    } else {
        binding.relays.clone()
    };
    relay::validate_relays(&relays, allow_loopback)?;
    if binding.recipient_hex.len() != 64 || binding.recipient_hex == account {
        return Err("a distinct recipient account is required".into());
    }
    if !binding.extra_recipients.is_empty() {
        if command.conversation.mode != marmot_worker_runtime::MarmotConversationMode::Group {
            return Err("multiple recipient accounts require an explicit group".into());
        }
        command.conversation.validate()?;
    }
    Ok(Gate {
        response: json!({}),
        publish: None,
        pull: Some(Pull {
            filters: vec![json!({
                "kinds": [5, 30443],
                "authors": std::iter::once(binding.recipient_hex.clone())
                    .chain(binding.extra_recipients.iter().cloned())
                    .collect::<Vec<_>>(),
                "limit": 20
            })],
            relays,
            sync_pages: Vec::new(),
            purpose: "establish".into(),
            operation_id: operation,
            fault: command.fault.clone(),
            conversation: command.conversation.clone(),
            migration_source,
        }),
        hide: false,
        follow_push: false,
    })
}

async fn establish_from(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    operation_id: &str,
    relays: Vec<String>,
    events: Vec<Value>,
    conversation: &ConversationConfig,
    migration_source: Option<&str>,
    allow_loopback: bool,
) -> std::result::Result<Value, String> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    #[cfg(mdk_selected_queries)]
    if granular::retained_runtime(&row, allow_loopback) {
        let scope = granular::ScopedAccount::open_operational(sql, storage_key, project, &row, allow_loopback)?
            .ok_or("scoped conversation establishment is unavailable")?;
        return scope.establish_retained(operation_id, conversation, &events, relays, migration_source).await;
    }
    let _ = allow_loopback;
    let mut scoped = granular::ScopedAccount::open(sql, storage_key, project, &row)?
        .filter(granular::ScopedAccount::supports_conversation_admission);
    let session = match scoped.as_mut() {
        Some(scope) => scope.protocol()?,
        None => open_committed(sql, storage_key, project, &row)?,
    };
    let mut binding = session.binding().map_err(|error| error.to_string())?;
    let recover = |scope: Option<&mut granular::ScopedAccount<'_>>, group: &str, relays: &[String]| {
        match scope {
            Some(scope) => scope.recover_welcome(&session, operation_id, group, relays),
            None => recovery_response(&session, operation_id, group, relays),
        }
    };
    if let Some(source) = migration_source {
        if let Some(saved) = binding.migrations.get(operation_id) {
            if !saved.pending() {
                return Ok(migration_view(operation_id, saved));
            }
            validate_target_profile(&session, saved, conversation)?;
            let relays = if saved.welcome_relays.is_empty() { &binding.relays } else { &saved.welcome_relays };
            return recover(scoped.as_mut(), &saved.target_group, relays);
        }
        if binding.group_id_hex.as_deref() != Some(source)
            || binding.migrations.values().any(ConversationMigration::pending)
        {
            return Err("conversation migration changed while discovering packages".into());
        }
    } else if let Some(group) = binding.group_id_hex.as_ref() {
        let relays = if binding.welcome_relays.is_empty() { &binding.relays } else { &binding.welcome_relays };
        return recover(scoped.as_mut(), group, relays);
    }
    let reusable = match scoped.as_mut() {
        Some(scope) => scope.reusable_conversation(&session, conversation, migration_source)?,
        None => session.reusable_conversation(conversation, migration_source).map_err(|error| error.to_string())?,
    };
    if let Some(group_id) = reusable {
        let group = hex::encode(group_id.as_slice());
        let (route, welcome_relays) = session.conversation_route(&group_id).map_err(|error| error.to_string())?;
        if let Some(source) = migration_source {
            binding.migrations.insert(operation_id.to_owned(), ConversationMigration {
                source_group: source.to_owned(), target_group: group.clone(), target_route: route,
                welcome_relays: welcome_relays.clone(), prepared_at_ms: marmot_worker_runtime::clock::unix_ms(), committed: false, cancelled: false,
            });
        } else {
            binding.group_id_hex = Some(group.clone());
            binding.nostr_group_hex = Some(route);
            binding.welcome_relays = welcome_relays.clone();
        }
        let response_relays = if welcome_relays.is_empty() { binding.relays.clone() } else { welcome_relays };
        session.storage().set_binding(binding, false).map_err(|error| error.to_string())?;
        return match scoped {
            Some(mut scope) => {
                let response = scope.recover_welcome(&session, operation_id, &group, &response_relays)?;
                scope.commit_protocol(&session)?;
                Ok(response)
            }
            None => {
                persist_session(sql, storage_key, project, &session, row.revision as u64)?;
                recovery_response(&session, operation_id, &group, &response_relays)
            }
        };
    }

    let packages = establishment_packages(&binding, &events)?;
    let welcome_operation = migration_source.map_or_else(|| operation_id.to_owned(), |_| format!("migration-welcome:{operation_id}"));
    match scoped.as_mut() {
        Some(scope) => {
            if let Some(group) = scope.consult_welcome_admission(&session, &welcome_operation)? {
                if session.conversation_membership(&group).map_err(|error| error.to_string())?.is_none() {
                    return Err("conversation member accounts do not match the authorized accounts".into());
                }
                return scope.recover_welcome(&session, operation_id, &hex::encode(group.as_slice()), &relays);
            }
        }
        None => consult_operation(sql, &session, project, &storage_key, &welcome_operation)?,
    }
    let (group_id, _) = session
        .create_conversation(&welcome_operation, &conversation.name, packages, relays.clone(),
            migration_source.map(|source| (operation_id, source)))
        .await
        .map_err(|error| error.to_string())?;
    if session.conversation_membership(&group_id).map_err(|error| error.to_string())?.is_none() {
        return Err("conversation member accounts do not match the authorized accounts".into());
    }
    let group = hex::encode(group_id.as_slice());
    match scoped {
        Some(scope) => {
            let response = recovery_response(&session, operation_id, &group, &relays)?;
            scope.commit_welcome(&session, &welcome_operation)?;
            Ok(response)
        }
        None => {
            persist_session(sql, storage_key, project, &session, row.revision as u64)?;
            recovery_response(&session, operation_id, &group, &relays)
        }
    }
}

fn establishment_packages(binding: &marmot_worker_runtime::AccountBinding, events: &[Value])
    -> std::result::Result<Vec<cgka_traits::KeyPackage>, String>
{
    let mut packages = Vec::new();
    for recipient in std::iter::once(binding.recipient_hex.as_str())
        .chain(binding.extra_recipients.iter().map(String::as_str))
    {
        let found = Session::recipient_key_packages(events, recipient);
        if found.is_empty() {
            return Err("recipient key package was not found".into());
        }
        packages.extend(found);
    }
    Ok(packages)
}

fn response_gate(response: Value) -> Gate {
    Gate { response, publish: None, pull: None, hide: false, follow_push: false }
}

fn migration_id(command: &Command) -> std::result::Result<&str, String> {
    command.operation_id.as_deref().or(command.operation_id_camel.as_deref())
        .filter(|id| id.len() <= 96 && valid_name(id))
        .ok_or_else(|| "migration operation id is invalid".into())
}

fn migration_test_id(id: &str) -> String {
    format!("migration-test:{id}")
}

fn migration_view(id: &str, saved: &ConversationMigration) -> Value {
    json!({
        "ok": true, "migrationId": id, "migrationStatus": if saved.committed { "committed" } else if saved.cancelled { "cancelled" } else { "pending" },
        "sourceConversationId": saved.source_group, "targetConversationId": saved.target_group,
    })
}

fn validate_target_profile(session: &Session, saved: &ConversationMigration, config: &ConversationConfig) -> std::result::Result<GroupId, String> {
    let target = decode_group(Some(saved.target_group.clone()))?;
    if session.conversation_profile(&target).map_err(|error| error.to_string())?.as_ref() != Some(config) {
        return Err("migration target differs from current conversation configuration".into());
    }
    Ok(target)
}

fn migration_target_ready(session: &Session, saved: &ConversationMigration, target: &GroupId) -> std::result::Result<bool, String> {
    let onboarding = session.conversation_onboarding_view(&saved.target_group).map_err(|error| error.to_string())?;
    migration_target_ready_with_onboarding(session, saved, target, &onboarding)
}

fn migration_target_ready_with_onboarding(session: &Session, saved: &ConversationMigration, target: &GroupId, onboarding: &Value) -> std::result::Result<bool, String> {
    let cursors = session.storage().sync_cursors().map_err(|error| error.to_string())?;
    if !["group-445", "group-gossip"].into_iter().all(|prefix| {
        let stream = format!("{prefix}:{}", saved.target_route);
        cursors.iter().any(|cursor| cursor.stream == stream && cursor.caught_up
            && cursor.updated_at_ms > saved.prepared_at_ms)
    }) {
        return Ok(false);
    }
    let members = session.conversation_membership(target).map_err(|error| error.to_string())?;
    let tokens = session.select_push_tokens(target).map_err(|error| error.to_string())?;
    Ok(onboarding["conversationReady"] == true && members.is_some() && !tokens.is_empty())
}

const SYNC_PAGE_LIMIT: usize = 20;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::durable) struct JoinedRoute {
    group: String,
    welcome: String,
    route: String,
}

#[derive(Clone)]
struct SyncPlan {
    stream: String,
    scoped_group: Option<String>,
    #[cfg(mdk_selected_queries)]
    joined: Option<JoinedRoute>,
    #[cfg(mdk_selected_queries)]
    scoped_route: Option<String>,
    expected: Option<marmot_worker_runtime::SyncCursor>,
    account: String,
    owner: marmot_worker_runtime::AccountBinding,
}

const TEST_SYNC_AFTER_INGRESS: &str = "sync_after_ingress";

fn sync_plan(
    sql: &AccountSql,
    storage_key: [u8; 32],
    allow_loopback: bool,
    project: &str,
    command: &Command,
) -> std::result::Result<Gate, String> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    #[cfg(mdk_selected_queries)]
    if granular::retained_runtime(&row, allow_loopback) {
        let (state, runnable) = granular::retained_sync_metadata(sql, storage_key, project, &row, command)?;
        if runnable && command.message.as_ref().is_none_or(|value| value["relayOnly"] != true) {
            return Ok(response_gate(json!({"projectId":project,"recoveryRequired":true})));
        }
        return plan_sync(state.binding, state.cursors, row.account_hex, allow_loopback, command, Some(&state.groups), &state.joined);
    }
    let session = match granular::ScopedAccount::open(sql, storage_key, project, &row)? {
        Some(mut scope) => scope.protocol()?,
        None => open_committed(sql, storage_key, project, &row)?,
    };
    verify_configured_identity(&session, command)?;
    let binding = session.binding().map_err(|error| error.to_string())?;
    let cursors = session.storage().sync_cursors().map_err(|error| error.to_string())?;
    plan_sync(binding, cursors, session.public_key_hex(), allow_loopback, command, None, &[])
}

fn plan_sync(
    binding: marmot_worker_runtime::AccountBinding,
    stored_cursors: Vec<marmot_worker_runtime::SyncCursor>,
    recipient: String,
    allow_loopback: bool,
    command: &Command,
    scoped_groups: Option<&[GroupId]>,
    joined: &[JoinedRoute],
) -> std::result::Result<Gate, String> {
    let relays = if allow_loopback && !command.relays.is_empty() {
        command.relays.clone()
    } else {
        binding.relays.clone()
    };
    relay::validate_relays(&relays, allow_loopback)?;
    let mut filters = Vec::new();
    let mut sync_pages = Vec::new();
    let mut add_stream = |stream: String, filter: Value, scoped_group: Option<String>, _route: Option<String>, _joined: Option<JoinedRoute>| {
        let expected = stored_cursors.iter().find(|cursor| cursor.stream == stream).cloned();
        let since = expected.as_ref().map_or(0, |cursor| cursor.since);
        let until = expected.as_ref().and_then(|cursor| cursor.until);
        filters.push(cursor_filter(filter, since, until));
        sync_pages.push(SyncPlan { stream, scoped_group,
            #[cfg(mdk_selected_queries)]
            joined: _joined,
            #[cfg(mdk_selected_queries)]
            scoped_route: _route,
            expected, account: recipient.clone(), owner: binding.clone() });
    };
    let mut routes = binding.nostr_group_hex.iter().map(|route| (route, binding.group_id_hex.as_ref())).collect::<Vec<_>>();
    routes.extend(binding.migrations.values().filter(|saved| saved.pending())
        .map(|saved| (&saved.target_route, Some(&saved.target_group))));
    for &(route, group) in &routes {
        let scoped_group = if let Some(known) = scoped_groups {
            let group = group.ok_or("scoped sync group is unavailable")?;
            if !known.iter().any(|id| hex::encode(id.as_slice()) == *group) {
                continue;
            }
            Some(group.clone())
        } else {
            None
        };
        for (prefix, kinds) in [("group-445", &[445][..]), ("group-gossip", &[447, 448, 449][..])] {
            let stream = if binding.migrations.values().all(|saved| !saved.committed)
                && binding.nostr_group_hex.as_ref() == Some(route) {
                prefix.to_owned()
            } else {
                format!("{prefix}:{route}")
            };
            let installation = joined.iter().find(|joined| group.is_some_and(|group| group == &joined.group)).cloned();
            add_stream(stream, json!({"kinds": kinds, "#h": [route], "limit": SYNC_PAGE_LIMIT}), scoped_group.clone(), scoped_groups.map(|_| route.clone()), installation);
        }
    }
    for route in joined.iter().filter(|joined| routes.iter().all(|(route, group)| route.as_str() != joined.route.as_str() || group.is_none_or(|group| group != &joined.group))) {
        for (prefix, kinds) in [("445", &[445][..]), ("gossip", &[447, 448, 449][..])] {
            let stream = format!("joined:{}:{prefix}:{}-{}", route.group, route.welcome, route.route);
            add_stream(stream, json!({"kinds":kinds,"#h":[route.route],"limit":SYNC_PAGE_LIMIT}),
                Some(route.group.clone()), Some(route.route.clone()), Some(route.clone()));
        }
    }
    add_stream("inbox-1059".into(), json!({"kinds": [1059], "#p": [recipient], "limit": SYNC_PAGE_LIMIT}), None, None, None);
    Ok(Gate {
        response: json!({
            "syncCursors": stored_cursors.iter().map(|cursor| json!({
                "stream": cursor.stream,
                "since": cursor.since,
                "until": cursor.until,
                "caughtUp": cursor.caught_up
            })).collect::<Vec<_>>()
        }),
        publish: None,
        pull: Some(Pull {
            relays,
            filters,
            sync_pages,
            purpose: "sync".into(),
            operation_id: String::new(),
            fault: command.fault.as_ref()
                .filter(|fault| allow_loopback && fault.as_str() == TEST_SYNC_AFTER_INGRESS)
                .cloned(),
            conversation: ConversationConfig::default(),
            migration_source: None,
        }),
        hide: false,
        follow_push: false,
    })
}

async fn ingest_pulled(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    relay_pages: Vec<std::result::Result<Vec<Value>, String>>,
    plan: &SyncPlan,
    filter: &marmot_worker_runtime::RelayFilter,
    fail_after_ingress: bool,
) -> std::result::Result<Value, String> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    #[cfg(mdk_selected_queries)]
    if granular::is_retained_rehearsal(&row) {
        return granular::ingest_sync(sql, storage_key, project, &row, plan, relay_pages, filter, fail_after_ingress).await;
    }
    let mut scoped = granular::ScopedAccount::open(sql, storage_key, project, &row)?;
    let session = match scoped.as_mut() {
        Some(scope) => scope.protocol()?,
        None => open_committed(sql, storage_key, project, &row)?,
    };
    if !sync_matches(&session, plan)? {
        return Ok(json!({"stream":plan.stream,"failed":true,"hold":"stale_page","ingested":0}));
    }
    let result = match apply_sync_page(&session, &relay_pages, plan, filter, fail_after_ingress, None, None).await {
        Ok(result) => result,
        Err(error) => {
            drop(session);
            drop(scoped);
            clear_sync_ready(sql, storage_key, project, &plan.stream)?;
            return Err(error);
        }
    };
    if let Some(scope) = scoped {
        scope.commit_protocol(&session)?;
    } else {
        commit_account(sql, storage_key, project, &session, Some(row.revision as u64), None)?;
    }
    Ok(result)
}

fn sync_matches(session: &Session, plan: &SyncPlan) -> std::result::Result<bool, String> {
    let current = session.storage().sync_cursors().map_err(|error| error.to_string())?;
    let binding = session.binding().map_err(|error| error.to_string())?;
    Ok(sync_window_matches(&binding, &current, &session.public_key_hex(), plan))
}

fn sync_window_matches(
    binding: &marmot_worker_runtime::AccountBinding, current: &[marmot_worker_runtime::SyncCursor],
    account: &str, plan: &SyncPlan,
) -> bool {
    current.iter().find(|cursor| cursor.stream == plan.stream) == plan.expected.as_ref()
        && account == plan.account
        && binding.relays == plan.owner.relays
        && binding.nostr_group_hex == plan.owner.nostr_group_hex
        && binding.group_id_hex == plan.owner.group_id_hex
        && binding.migrations == plan.owner.migrations
}

struct VerifiedSyncPage {
    verified: BTreeMap<(u64, String), marmot_worker_runtime::VerifiedRelayEvent>,
    hold: Option<&'static str>,
    until: Option<u64>,
}

fn verify_sync_page(
    relay_pages: &[std::result::Result<Vec<Value>, String>],
    filter: &marmot_worker_runtime::RelayFilter,
) -> VerifiedSyncPage {
    let mut verified = BTreeMap::new();
    let mut hold = None;
    let mut until = None;
    for page in relay_pages {
        let Ok(page) = page else {
            hold.get_or_insert("relay_unavailable");
            continue;
        };
        let full = page.len() >= SYNC_PAGE_LIMIT;
        let mut positions = std::collections::BTreeSet::new();
        for event in page {
            if let Some(event) = Session::verify_relay_event(event.clone(), filter) {
                positions.insert(event.position.clone());
                verified.entry(event.position.clone()).or_insert(event);
            }
        }
        if full {
            if positions.len() < SYNC_PAGE_LIMIT {
                hold.get_or_insert("relay_page_incomplete");
            } else if let Some((oldest, _)) = positions.first() {
                until = Some(until.map_or(*oldest, |boundary: u64| boundary.max(*oldest)));
            }
        }
    }
    VerifiedSyncPage {verified, hold, until}
}

async fn apply_sync_page(
    session: &Session,
    relay_pages: &[std::result::Result<Vec<Value>, String>],
    plan: &SyncPlan,
    filter: &marmot_worker_runtime::RelayFilter,
    fail_after_ingress: bool,
    group: Option<(&cgka_traits::GroupId, bool)>,
    mut deferred: Option<&mut std::collections::BTreeSet<String>>,
) -> std::result::Result<Value, String> {
    let VerifiedSyncPage {verified, mut hold, until} = verify_sync_page(relay_pages, filter);
    let newest = verified.last_key_value().map(|((stamp, _), _)| *stamp);
    let mut chats = Vec::new();
    let mut remaining = verified.into_values().peekable();
    while let Some(event) = remaining.next() {
        let id = deferred.as_ref().map(|_| event.position.1.clone());
        let ingress = match group {
            Some((group, convergence_parked)) => session.ingest_verified_relay_event_in_group(group, event, convergence_parked).await,
            None => session.ingest_verified_relay_event(event).await,
        }.map_err(|error| error.to_string())?;
        if fail_after_ingress && !ingress.chats.is_empty() {
            return Err("injected late ingress failure".to_owned());
        }
        if ingress.needs_relay_retry {
            hold = Some("unowned_ingress");
            if let Some(deferred) = deferred.as_deref_mut() {
                deferred.extend(id);
                deferred.extend(remaining.map(|event| event.position.1));
                break;
            }
        }
        chats.extend(ingress.chats);
        #[cfg(mdk_selected_queries)]
        if let Some((group, _)) = group {
            // An epoch change can release older, already-owned input. Do
            // not let the next relay event overtake that replay in the
            // same transaction. The untouched suffix retains its window.
            if remaining.peek().is_some()
                && session.storage().buffered_replay_wakes().map_err(|error| error.to_string())?.contains(group)
            {
                hold = Some("unowned_ingress");
                if let Some(deferred) = deferred.as_deref_mut() {
                    deferred.extend(remaining.map(|event| event.position.1));
                }
                break;
            }
        }
    }

    commit_sync_window(session, plan, hold, until, newest, chats)
}

fn commit_sync_window(
    session: &Session, plan: &SyncPlan, mut hold: Option<&'static str>,
    until: Option<u64>, newest: Option<u64>, chats: Vec<String>,
) -> std::result::Result<Value, String> {
    let stream = &plan.stream;
    use marmot_worker_runtime::SyncPage;
    let page = match (hold, until, newest) {
        (Some(_), _, _) => SyncPage::Hold,
        (None, Some(until), Some(newest)) => {
            if plan.expected.as_ref().and_then(|cursor| cursor.until) == Some(until) {
                hold = Some("timestamp_saturated");
            }
            SyncPage::Backfill { until, newest, boundary_ids: &[] }
        }
        (None, _, newest) => SyncPage::Complete { newest },
    };
    session.note_sync_result(stream, page).map_err(|error| error.to_string())?;
    let cursor = session.storage().sync_cursors().map_err(|error| error.to_string())?
        .into_iter().find(|cursor| cursor.stream == *stream).ok_or("missing synchronization cursor")?;
    Ok(json!({
        "stream": stream,
        "chats": chats,
        "ingested": chats.len(),
        "failed": hold.is_some(),
        "hold": hold,
        "since": cursor.since,
        "until": cursor.until,
        "caughtUp": cursor.caught_up
    }))
}

fn clear_sync_ready(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    stream: &str,
) -> std::result::Result<(), String> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    let mut scoped = granular::ScopedAccount::open(sql, storage_key, project, &row)?;
    let session = match scoped.as_mut() {
        Some(scope) => scope.protocol()?,
        None => open_committed(sql, storage_key, project, &row)?,
    };
    session.note_sync_page(stream, &[], 20, false).map_err(|error| error.to_string())?;
    if let Some(scope) = scoped {
        scope.commit_protocol(&session)?;
    } else {
        commit_account(sql, storage_key, project, &session, Some(row.revision as u64), None)?;
    }
    Ok(())
}

fn cursor_filter(mut filter: Value, since: u64, until: Option<u64>) -> Value {
    if since == 0 && until.is_none() {
        return filter;
    }
    if let Some(map) = filter.as_object_mut() {
        if since > 0 {
            map.insert("since".into(), json!(since));
        }
        if let Some(until) = until {
            map.insert("until".into(), json!(until));
        }
    }
    filter
}

fn open_session(
    sql: &AccountSql,
    loaded: &Option<Row>,
    storage_key: [u8; 32],
    project: &str,
    allow_loopback: bool,
    command: &Command,
) -> std::result::Result<Session, String> {
    if let Some(row) = loaded {
        let session = open_committed(sql, storage_key, project, row)?;
        if let Some(secret) = command.sender_secret_hex.as_deref() {
            let imported = Session::import(parse_secret(secret)?).map_err(|error| error.to_string())?;
            if imported.public_key_hex() != session.public_key_hex() {
                return Err("sender_identity_mismatch".into());
            }
        }
        return Ok(session);
    }
    if command.op != "onboard" && command.op != "init" {
        return Err("account is not initialized".into());
    }
    if granular::has_staging(sql)? || count_operations(sql)? != 0 || sql.exec("SELECT bucket FROM marmot_history_bucket LIMIT 1", None)
        .map_err(|error| error.to_string())?.raw().next().is_some()
    {
        return Err("account snapshot is missing from existing history".into());
    }
    let session = match command.sender_secret_hex.as_deref() {
        Some(secret) => Session::import(parse_secret(secret)?).map_err(|error| error.to_string())?,
        None if allow_loopback && command.generate_test_identity => {
            Session::generate().map_err(|error| error.to_string())?
        }
        None => return Err("sender_identity_required".into()),
    };
    hydrate(&session)?;
    Ok(session)
}

fn publish_job(
    configured_relays: impl FnOnce() -> std::result::Result<Vec<String>, String>,
    command: &Command,
    body: &Value,
    allow_loopback: bool,
) -> std::result::Result<Option<Publish>, String> {
    if !command.publish || body["retired"] == true || (command.op == "migrate_test" && body["operationId"].is_null()) {
        return Ok(None);
    }
    let publishing_trigger = command.op == "stage_push";
    if !publishing_trigger && body.get("messagePhase").and_then(|value| value.as_str()) == Some("relay_accepted")
    {
        return Ok(None);
    }
    let relays = if allow_loopback && !command.relays.is_empty() {
        command.relays.clone()
    } else {
        configured_relays()?
    };
    relay::validate_relays(&relays, allow_loopback)?;
    let operation_id = body
        .get("operationId")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_owned();
    let event = if command.op == "stage_push" {
        body.get("trigger").cloned().unwrap_or(Value::Null)
    } else if command.op == "key_package" || command.op == "maintain" {
        body.get("event").cloned().unwrap_or(Value::Null)
    } else if let Some(message) = body.get("message") {
        let message: TransportMessage = serde_json::from_value(message.clone()).map_err(|error| error.to_string())?;
        Session::transport_json(&message).map_err(|error| error.to_string())?
    } else if let Some(welcomes) = body.get("welcomes").and_then(|value| value.as_array()) {
        let welcome: TransportMessage = serde_json::from_value(welcomes[0].clone()).map_err(|error| error.to_string())?;
        Session::transport_json(&welcome).map_err(|error| error.to_string())?
    } else {
        return Err("nothing is prepared for publication".into());
    };
    let kind = if command.op == "stage_push" {
        PublishKind::Push
    } else {
        PublishKind::Message
    };
    Ok(Some(Publish {
        operation_id,
        relays,
        event,
        kind,
    }))
}

async fn publish_and_record(
    state: &State,
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    operation_id: &str,
    kind: &str,
    relays: &[String],
    event: &Value,
    allow_loopback: bool,
) -> Result<String> {
    let event_id = event
        .get("id")
        .and_then(|item| item.as_str())
        .unwrap_or_default()
        .to_owned();
    if event_id.is_empty() {
        return Err(Error::RustError("event id is missing".into()));
    }
    let attempt_id = publication::new_attempt_id();
    // The relay runs outside the SQLite gate. Keep the operation live until
    // its acknowledgement has passed that gate or this invocation is dropped.
    let _publication = sql.track_publication(operation_id);
    let destination = relays.first().cloned().unwrap_or_default();
    let sql_begin = sql.clone();
    let project_begin = project.to_owned();
    let operation_begin = operation_id.to_owned();
    let kind_begin = kind.to_owned();
    let attempt_begin = attempt_id.clone();
    let event_begin = event_id.clone();
    let destination_begin = destination.clone();
    let started = state
        .block_concurrency_while(async move {
            Ok(begin_attempt(
                &sql_begin,
                storage_key,
                &project_begin,
                &operation_begin,
                &kind_begin,
                &attempt_begin,
                &event_begin,
                &destination_begin,
                allow_loopback,
            )
            .await)
        })
        .await?;
    let started = started.map_err(|error| Error::RustError(sanitize(&error)))?;
    if !started {
        return Ok("relay_accepted".into());
    }
    let publication = match relay::publish_event(relays, event, allow_loopback, &attempt_id).await {
        Ok(publication) => publication,
        Err(error) => relay::RelayPublication {
            event_id: event_id.clone(),
            attempt_id: attempt_id.clone(),
            outcome: "unobservable".into(),
            relay: destination.clone(),
            reason: if error.contains("timed out") {
                "publication_timeout".into()
            } else {
                "relay_disconnected".into()
            },
            retryable: true,
            started_ms: 0,
            finished_ms: 0,
        },
    };
    let sql_ack = sql.clone();
    let project_ack = project.to_owned();
    let operation_ack = operation_id.to_owned();
    let kind_ack = kind.to_owned();
    let phase = state
        .block_concurrency_while(async move {
            Ok(acknowledge(
                &sql_ack,
                storage_key,
                &project_ack,
                &operation_ack,
                &kind_ack,
                publication,
                allow_loopback,
            )
            .await)
        })
        .await?;
    phase.map_err(|error| Error::RustError(sanitize(&error)))
}

async fn begin_attempt(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    operation_id: &str,
    kind: &str,
    attempt_id: &str,
    event_id: &str,
    destination: &str,
    allow_loopback: bool,
) -> std::result::Result<bool, String> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    if let Some((granular::AttemptMutationResult::Start(started), _)) = granular::mutate_attempt(
        sql, storage_key, project, &row, operation_id, AttemptIdentity { event: event_id, id: attempt_id, destination },
        granular::AttemptMutation::Start, kind == "push", None, allow_loopback,
    ).await? { return Ok(started); }
    if kind != "push" {
        if let Some((started, _)) = granular::mutate(sql, storage_key, project, &row, operation_id, |record| {
            use marmot_worker_runtime::{apply_network_attempt, AttemptStart};
            use granular::Mutation;
            if !marmot_worker_runtime::event_matches_publication(record, event_id) {
                return Err("attempt does not match the prepared event".into());
            }
            Ok(match apply_network_attempt(record, "message", attempt_id, event_id, destination) {
                AttemptStart::Accepted => Mutation::Unchanged(false),
                AttemptStart::AlreadyRecorded => Mutation::Unchanged(true),
                AttemptStart::Recorded => Mutation::Receipt(true),
                AttemptStart::Conflict => return Err("attempt identity conflicts with the prepared event".into()),
            })
        }, None)? { return Ok(started); }
    }
    let session = open_committed(sql, storage_key, project, &row)?;
    if kind == "push" {
        let publication = session.storage().publication(operation_id).map_err(|error| error.to_string())?
            .ok_or("push publication is missing")?;
        validate_push_attempt(&session, operation_id, &publication, event_id)?;
    }
    let role = if kind == "push" { "push" } else { "message" };
    let started = session
        .begin_network_attempt(operation_id, role, attempt_id, event_id, destination)
        .map_err(|error| error.to_string())?;
    if started {
        persist_session(sql, storage_key, project, &session, row.revision as u64)?;
    }
    Ok(started)
}

fn validate_push_attempt(
    session: &Session, operation_id: &str,
    publication: &marmot_worker_runtime::PreparedPublication, event_id: &str,
) -> std::result::Result<(), String> {
    let accepted = publication.publications.iter().any(|record| {
        record.role == "push" && record.event_id == event_id && record.phase == "relay_accepted"
    });
    validate_push_attempt_with_evidence(session, operation_id, publication, event_id, accepted)
}

fn validate_push_attempt_with_evidence(
    session: &Session, operation_id: &str,
    publication: &marmot_worker_runtime::PreparedPublication, event_id: &str, accepted: bool,
) -> std::result::Result<(), String> {
    if accepted {
        return Ok(());
    }
    if marmot_worker_runtime::clock::unix_ms().saturating_sub(publication.started_at_ms) >= MAX_PUSH_AGE_MS {
        return Err("push trigger is no longer prepared".into());
    }
    let bytes = publication.push_trigger.as_deref().ok_or("push trigger is no longer prepared")?;
    let envelope: Value = serde_json::from_slice(bytes).map_err(|_| "push trigger is malformed")?;
    if envelope.is_array() {
        let binding = session.binding().map_err(|error| error.to_string())?;
        if binding.recipient_hex != publication.recipient_hex
            || !push_conversation_allowed(session, operation_id, &publication.group_id)?
        {
            return Err("push conversation changed".into());
        }
        let authorized = session.select_push_tokens(&publication.group_id).map_err(|error| error.to_string())?
            .iter().map(wake_capability).collect::<std::result::Result<Vec<_>, _>>()?;
        let (_, jobs, _) = revalidate_trigger_envelope(&envelope, &authorized);
        if !jobs.iter().any(|job| job.event["id"].as_str() == Some(event_id)) {
            return Err("push capability changed before publication".into());
        }
    } else if envelope["id"].as_str() != Some(event_id) {
        return Err("push attempt does not match the prepared trigger".into());
    }
    Ok(())
}

async fn acknowledge(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    operation_id: &str,
    kind: &str,
    publication: relay::RelayPublication,
    allow_loopback: bool,
) -> std::result::Result<String, String> {
    acknowledge_inner(sql, storage_key, project, operation_id, kind, publication, None, allow_loopback).await.map(|(phase, _)| phase)
}

async fn acknowledge_inner(
    sql: &AccountSql, storage_key: [u8; 32], project: &str, operation_id: &str,
    kind: &str, publication: relay::RelayPublication, fault: Option<&str>, allow_loopback: bool,
) -> std::result::Result<(String, Option<granular::Trace>), String> {
    use granular::Mutation;
    use marmot_worker_runtime::{apply_message_receipt, apply_trigger_receipt};
    let row = load(sql)?.ok_or("account is not initialized")?;
    let outcome = match publication.outcome.as_str() {
        "relay_accepted" => "relay_accepted",
        "rejected" => "rejected",
        _ if kind == "push" => "unobservable",
        _ => "completion_unknown",
    };
    let reason = if kind == "push" && outcome == "unobservable" && !publication.retryable { "push_unobservable" } else { &publication.reason };
    if let Some((granular::AttemptMutationResult::Receipt(phase), trace)) = granular::mutate_attempt(
        sql, storage_key, project, &row, operation_id,
        AttemptIdentity { event: &publication.event_id, id: &publication.attempt_id, destination: &publication.relay },
        granular::AttemptMutation::Receipt { outcome, reason }, kind == "push", fault, allow_loopback,
    ).await? { return Ok((phase, Some(trace))); }
    if kind != "push" && outcome == "relay_accepted" && fault.is_none() {
        if let Some((phase, trace)) = granular::settle_indexed_message(
            sql, storage_key, project, &row, operation_id, &publication.event_id,
            &publication.relay, &publication.attempt_id, reason,
        )? {
            return Ok((phase, Some(trace)));
        }
    }

    if let Some((phase, trace)) = granular::mutate(sql, storage_key, project, &row, operation_id, |record| {
        if kind == "push" {
            let server = trigger_ack_server(record, &publication.event_id, &publication.attempt_id, outcome, true)?;
            let (phase, changed) = apply_trigger_receipt(record, outcome, &publication.event_id, &publication.relay, &publication.attempt_id, reason, &server);
            Ok(if changed { Mutation::Receipt(phase) } else { Mutation::Unchanged(phase) })
        } else {
            let applied = apply_message_receipt(record, outcome, &publication.event_id, &publication.relay, &publication.attempt_id, reason)
                .map_err(|error| error.to_string())?;
            let phase = record.message_phase.clone();
            Ok(match applied { None => Mutation::Unchanged(phase), Some(false) => Mutation::Receipt(phase), Some(true) => Mutation::Combined })
        }
    }, fault)? { return Ok((phase, Some(trace))); }
    let (session, opened) = if granular::format(&row)? {
        granular::open_traced(sql, storage_key, project, &row, operation_id)?
    } else {
        let session = open_committed(sql, storage_key, project, &row)?;
        let mut trace = granular::Trace::default();
        trace.snapshot_open(row.sealed.len());
        (session, trace)
    };
    let phase = if kind == "push" {
        let stored = session.storage().publication(operation_id).map_err(|error| error.to_string())?.ok_or("push publication is missing")?;
        let server = trigger_ack_server(&stored, &publication.event_id, &publication.attempt_id, outcome, granular::format(&row)?)?;
        session.note_trigger(operation_id, outcome, &publication.event_id, &publication.relay, &publication.attempt_id, reason, &server)
            .map_err(|error| error.to_string())?
    } else {
        session.note_message_outcome(operation_id, outcome, &publication.event_id, &publication.relay, &publication.attempt_id, reason)
            .await.map_err(|error| error.to_string())?;
        session.storage().publication(operation_id).map_err(|error| error.to_string())?
            .map(|stored| stored.message_phase).unwrap_or_else(|| outcome.to_owned())
    };
    let mut trace = commit_account_traced(sql, storage_key, project, &session, Some(row.revision as u64), fault)?;
    trace.include_open(opened);
    Ok((phase, Some(trace)))
}

fn trigger_ack_server(
    record: &marmot_worker_runtime::PreparedPublication, event_id: &str, attempt_id: &str,
    phase: &str, require_evidence: bool,
) -> std::result::Result<String, String> {
    let mut recorded = false;
    if require_evidence {
        for attempt in &record.publications {
            if attempt.attempt_id == attempt_id && (attempt.role != "push" || attempt.event_id != event_id) {
                return Err("push acknowledgement conflicts with the stored attempt".into());
            }
            recorded |= attempt.role == "push" && attempt.event_id == event_id;
        }
    }
    trigger_ack_server_with_evidence(record, event_id, phase, require_evidence, recorded)
}

fn trigger_ack_server_with_evidence(
    record: &marmot_worker_runtime::PreparedPublication, event_id: &str,
    phase: &str, require_evidence: bool, recorded: bool,
) -> std::result::Result<String, String> {
    if let Some(bytes) = record.push_trigger.as_deref() {
        let prepared = push_event_ids(bytes);
        let matches = prepared.iter().any(|id| id == event_id);
        if phase == "relay_accepted" && !prepared.is_empty() && !matches {
            return Err("push acknowledgement does not match the prepared trigger".into());
        }
        if !require_evidence || matches || recorded {
            return Ok(server_for_event(bytes, event_id));
        }
    } else if !require_evidence || recorded {
        return Ok(String::new());
    }
    Err("push acknowledgement lacks prepared or attempted evidence".into())
}

fn push_event_ids(bytes: &[u8]) -> Vec<String> {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    if let Some(id) = value.get("id").and_then(|item| item.as_str()) {
        ids.push(id.to_owned());
    }
    if let Some(id) = value.pointer("/event/id").and_then(|item| item.as_str()) {
        ids.push(id.to_owned());
    }
    if let Some(items) = value.as_array() {
        for item in items {
            if let Some(id) = item.pointer("/event/id").and_then(|value| value.as_str()) {
                ids.push(id.to_owned());
            }
        }
    }
    ids
}

fn server_for_event(bytes: &[u8], event_id: &str) -> String {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return String::new();
    };
    let Some(items) = value.as_array() else {
        return String::new();
    };
    for item in items {
        if item.pointer("/event/id").and_then(|value| value.as_str()) == Some(event_id) {
            return item
                .get("server")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_owned();
        }
    }
    String::new()
}

fn persist_session(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    session: &Session,
    revision: u64,
) -> std::result::Result<(), String> {
    commit_account(sql, storage_key, project, session, Some(revision), None)
}

fn commit_account(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    session: &Session,
    expected: Option<u64>,
    fault: Option<&str>,
) -> std::result::Result<(), String> {
    commit_account_traced(sql, storage_key, project, session, expected, fault).map(|_| ())
}

fn commit_account_traced(
    sql: &AccountSql, storage_key: [u8; 32], project: &str, session: &Session,
    expected: Option<u64>, fault: Option<&str>,
) -> std::result::Result<granular::Trace, String> {
    remember_consistent(session)?;
    let pending = session
        .storage()
        .take_pending_tombstones()
        .map_err(|error| error.to_string())?;
    let original = session.storage().history_manifest().map_err(|error| error.to_string())?;
    let next = advance(session, expected)?;
    let writer = writer_id()?;
    let account = session.public_key_hex();
    let floors = floor_map(session)?;
    let stamped = pending
        .into_iter()
        .map(|stone| stamp_tombstone(stone, &storage_key, project, &account, next, &writer))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let mut trace = granular::Trace::default();
    let mut sealed_candidate_bytes = None;
    let mut history_corruption = false;
    let result = sql.transaction(|| {
        granular::verify_history_hold(sql)?;
        // The snapshot and index advance in one transaction. An exception from
        // this callback rolls back both, including writes made before a lost CAS.
        if fault == Some("before_index_insert") {
            return Err("crash_injected:before_index_insert".into());
        }
        if granular::adaptive_active(sql)? {
            let previous = load(sql)?.ok_or("account is not initialized")?;
            if expected != Some(previous.revision as u64) || fault == Some("lose_history_cas") {
                return Err("revision_conflict".into());
            }
            trace = granular::commit_adaptive(sql, storage_key, project, &previous, session, next, &writer, &floors, &stamped, fault)?;
            if fault == Some("before_head") { return Err("crash_injected:before_head".into()); }
            if fault == Some("sqlite_full") { return Err("SQLITE_FULL: injected quota failure".into()); }
            return Ok(());
        }
        let mut manifest = original.clone().unwrap_or_default();
        let touched_bucket_peak = write_pending_operations(sql, &stamped, &mut manifest)
            .map_err(|error| {
                history_corruption = matches!(error, HistoryReadError::Corrupt(_));
                String::from(error)
            })?;
        if fault == Some("after_index_insert") {
            return Err("crash_injected:after_index_insert".into());
        }
        manifest.revision = next;
        manifest.writer = writer.clone();
        session.storage().set_history_manifest(manifest.clone()).map_err(|error| error.to_string())?;
        if granular::active(sql)? {
            let previous = load(sql)?.ok_or("account is not initialized")?;
            if expected != Some(previous.revision as u64) || fault == Some("lose_history_cas") { return Err("revision_conflict".into()); }
            trace = granular::commit(sql, storage_key, project, &previous, session, next, &writer, &floors, &manifest, stamped.len(), touched_bucket_peak)?;
            if fault == Some("before_head") { return Err("crash_injected:before_head".into()); }
            if fault == Some("sqlite_full") { return Err("SQLITE_FULL: injected quota failure".into()); }
            return Ok(());
        }
        let sealed = if fault == Some("capacity_candidate") {
            vec![0; MAX_SEALED_ACCOUNT_BYTES + 1]
        } else {
            session.seal(&storage_key, project).map_err(|error| error.to_string())?
        };
        if fault == Some("sqlite_full") {
            return Err("SQLITE_FULL: injected database or disk is full".into());
        }
        sealed_candidate_bytes = Some(sealed.len());
        let expected = if fault == Some("lose_history_cas") { expected.map(|value| value + 1) } else { expected };
        trace = granular::Trace::legacy_write(sealed.len());
        store(sql, expected, next, &writer, &account, &floors, &sealed)
    });
    if history_corruption {
        hold_history_integrity(sql)?;
    }
    if let Err(error) = &result {
        if let Some((kind, classification)) = capacity_failure_kind(error, sealed_candidate_bytes) {
            console_warn!("{}", json!({
                "event": "marmot_capacity_write_failure",
                "kind": kind,
                "classification": classification,
                "project": project,
                "expectedCommittedRevision": expected,
                "sealedCandidateBytes": sealed_candidate_bytes,
            }));
        }
    }
    result?;
    // Best-effort sidecar after successful commit. A missing stamp at the
    // committed revision is reported as unknown, including after process loss.
    let _ = sql.exec(
        "INSERT INTO marmot_write_observation (id, revision, committed_at_ms) VALUES (?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET revision = excluded.revision, committed_at_ms = excluded.committed_at_ms
         WHERE excluded.revision > marmot_write_observation.revision",
        vec![ACCOUNT.into(), (next as i64).into(), (marmot_worker_runtime::clock::unix_ms() as i64).into()],
    );
    for hook in session.take_commit_hooks() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(hook));
    }
    Ok(trace)
}

// Keep existing operator responses and admission semantics. This is diagnostic
// classification after the transaction callback has rolled back.
fn capacity_failure_kind(error: &str, candidate: Option<usize>) -> Option<(&'static str, &'static str)> {
    if error == granular::KEY_PACKAGE_SLOT_CAPACITY {
        Some(("elective_key_package_slot", "authoritative_transaction_check"))
    } else if error == granular::ELECTIVE_CAPACITY {
        Some(("elective_admission_reserve", "authoritative_transaction_check"))
    } else if candidate.is_some_and(|bytes| bytes > MAX_SEALED_ACCOUNT_BYTES) {
        Some(("application_capacity", "verified_candidate_limit"))
    } else if error.contains("SQLITE_FULL") || error.contains("database or disk is full") {
        Some(("sqlite_full", "provider_error_text"))
    } else if error.contains("capacity exhausted") {
        Some(("application_capacity", "application_error_text"))
    } else {
        None
    }
}

struct PushWork {
    jobs: Vec<(Value, Vec<String>)>,
    discover: Vec<String>,
    discovery_relays: Vec<String>,
    phase: Option<String>,
    trace: Option<granular::Trace>,
}

fn empty_push(phase: Option<String>) -> PushWork {
    PushWork {
        jobs: Vec::new(),
        discover: Vec::new(),
        discovery_relays: Vec::new(),
        phase,
        trace: None,
    }
}

fn push_conversation_allowed(session: &Session, operation_id: &str, group: &GroupId) -> std::result::Result<bool, String> {
    let binding = session.binding().map_err(|error| error.to_string())?;
    let group = hex::encode(group.as_slice());
    Ok(binding.group_id_hex.as_deref() == Some(group.as_str())
        || operation_id.strip_prefix("migration-test:").and_then(|id| binding.migrations.get(id))
            .is_some_and(|saved| saved.pending() && saved.target_group == group))
}

async fn prepare_push(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    operation_id: &str,
    allow_loopback: bool,
    rediscovery: bool,
) -> std::result::Result<PushWork, String> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    let scoped = granular::ScopedAccount::open_operational(sql, storage_key, project, &row, allow_loopback)?
        .map(|scope| scope.prepare_push(operation_id)).transpose()?.flatten();
    let (session, mut scoped) = if let Some((session, scope)) = scoped {
        (session, Some(scope))
    } else {
        (open_committed(sql, storage_key, project, &row)?, None)
    };
    let persist = |session: &Session, scoped: Option<granular::ScopedPush<'_>>| match scoped {
        Some(scope) => scope.commit(session).map(Some),
        None => persist_session(sql, storage_key, project, session, row.revision as u64).map(|()| None),
    };
    let stored = session
        .storage()
        .publication(operation_id)
        .map_err(|error| error.to_string())?
        .ok_or("publication missing")?;
    if stored.message_phase != "relay_accepted" {
        return Ok(empty_push(Some(stored.push_phase)));
    }
    if scoped.as_ref().map_or_else(|| stored.settled(), |scope| scope.settled()) {
        return Ok(empty_push(Some(stored.push_phase)));
    }
    let binding = session.binding().map_err(|error| error.to_string())?;
    if !push_conversation_allowed(&session, operation_id, &stored.group_id)?
        || binding.recipient_hex != stored.recipient_hex
        || marmot_worker_runtime::clock::unix_ms().saturating_sub(stored.started_at_ms) >= MAX_PUSH_AGE_MS
    {
        if sql.publication_in_flight(operation_id) {
            return Ok(empty_push(Some(stored.push_phase)));
        }
        let now = marmot_worker_runtime::clock::unix_ms();
        if let Some(scope) = scoped {
            scope.expire(now)?;
        } else {
            session.storage().expire_operation_push(operation_id, now).map_err(|error| error.to_string())?;
            persist(&session, None)?;
        }
        return Ok(empty_push(Some("expired".into())));
    }
    let discovery_relays = binding.relays.clone();
    let now = js_sys::Date::now() as u64;
    let directories = session
        .storage()
        .server_relays()
        .map_err(|error| error.to_string())?;
    let tokens = if let Some(scope) = &scoped {
        scope.select_tokens(&session).await?
    } else {
        session.select_push_tokens(&stored.group_id).map_err(|error| error.to_string())?
    };
    if let Some(bytes) = stored.push_trigger.as_deref() {
        if let Ok(envelope) = serde_json::from_slice::<Value>(bytes) {
            if envelope.get(0).and_then(|item| item.get("event")).is_some() {
                return retry_stored_push(
                    persist,
                    scoped,
                    operation_id,
                    allow_loopback,
                    rediscovery,
                    session,
                    &tokens,
                    &directories,
                    &discovery_relays,
                    envelope,
                    now,
                )
                .await;
            }
        }
    }
    if tokens.is_empty() {
        session
            .note_token_wait(operation_id)
            .map_err(|error| error.to_string())?;
        let trace = persist(&session, scoped)?;
        return Ok(PushWork { trace, ..empty_push(Some("token_unavailable".into())) });
    }
    let (jobs, envelope, discover, terminal) =
        build_trigger_batches(&tokens, &directories, allow_loopback, now, rediscovery).await?;
    if !envelope.is_empty() {
        let bytes = serde_json::to_vec(&envelope).map_err(|error| error.to_string())?;
        session
            .stage_push(operation_id, &bytes)
            .map_err(|error| error.to_string())?;
    }
    record_push_targets(&session, scoped.as_mut(), operation_id, &envelope, &terminal)?;
    if !discover.is_empty() && !rediscovery {
        let trace = if !envelope.is_empty() || !terminal.is_empty() {
            persist(&session, scoped)?
        } else {
            None
        };
        return Ok(PushWork {
            jobs: Vec::new(),
            discover,
            discovery_relays,
            phase: None,
            trace,
        });
    }
    if jobs.is_empty() {
        if terminal.is_empty() {
            session
                .note_push(operation_id, "unobservable", None)
                .map_err(|error| error.to_string())?;
        }
        let trace = persist(&session, scoped)?;
        return Ok(PushWork { trace, ..empty_push(Some("unobservable".into())) });
    }
    let trace = persist(&session, scoped)?;
    Ok(PushWork {
        jobs,
        discover: Vec::new(),
        discovery_relays,
        phase: None,
        trace,
    })
}

fn cached_inbox(
    directories: &[ServerRelays],
    server: &str,
    now: u64,
    allow_loopback: bool,
) -> Option<Vec<String>> {
    let found = directories.iter().find(|item| item.server_pubkey_hex == server)?;
    if !inbox::cache_fresh(found.observed_at_ms, now) {
        return None;
    }
    if found.negative {
        return Some(Vec::new());
    }
    Some(
        found
            .relays
            .iter()
            .filter(|url| relay::validate_relay(url, allow_loopback).is_ok())
            .cloned()
            .collect(),
    )
}

async fn retry_stored_push<'a>(
    persist: impl FnOnce(&Session, Option<granular::ScopedPush<'a>>) -> std::result::Result<Option<granular::Trace>, String>,
    mut scoped: Option<granular::ScopedPush<'a>>,
    operation_id: &str,
    allow_loopback: bool,
    rediscovery: bool,
    session: Session,
    tokens: &[marmot_worker_runtime::StoredWake],
    directories: &[ServerRelays],
    discovery_relays: &[String],
    envelope: Value,
    now: u64,
) -> std::result::Result<PushWork, String> {
    let mut authorized = Vec::new();
    for wake in tokens {
        authorized.push(wake_capability(wake)?);
    }
    let (updated, _jobs, _uncovered) = revalidate_trigger_envelope(&envelope, &authorized);
    let stored = session.storage().publication(operation_id).map_err(|error| error.to_string())?
        .ok_or("push publication is missing")?;
    let mut publish = Vec::new();
    let mut discover = Vec::new();
    let mut updated = updated;
    if let Some(items) = updated.as_array_mut() {
        for item in items.iter_mut() {
            let phase = item.get("phase").and_then(|value| value.as_str()).unwrap_or("prepared");
            if matches!(phase, "relay_accepted" | "retired" | "rejected" | "expired") {
                continue;
            }
            let server = item
                .get("server")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_owned();
            let event = item.get("event").cloned().unwrap_or(Value::Null);
            let Some(event_id) = event["id"].as_str() else {
                continue;
            };
            let indexed_attempts = scoped.as_mut().map(|scope| scope.network_attempts(event_id)).transpose()?.flatten();
            let attempts = indexed_attempts.unwrap_or_else(|| stored.publications.iter().filter(|record| record.role == "push"
                && record.event_id == event_id && !record.attempt_id.starts_with("target:")).count());
            if attempts >= MAX_TRIGGER_ATTEMPTS {
                item["phase"] = json!("expired");
                continue;
            }
            let mut relays = item
                .get("relays")
                .and_then(|value| value.as_array())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| value.as_str().map(str::to_owned))
                        .filter(|url| relay::validate_relay(url, allow_loopback).is_ok())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let failed = phase == "unobservable" || phase == "publication_attempted";
            if failed && !rediscovery {
                if !server.is_empty() && !discover.contains(&server) {
                    discover.push(server);
                }
                continue;
            }
            if rediscovery {
                if let Some(found) = cached_inbox(directories, &server, now, allow_loopback) {
                    if !found.is_empty() {
                        relays = found;
                        if let Some(map) = item.as_object_mut() {
                            map.insert("relays".into(), json!(relays));
                        }
                    }
                }
            }
            if relays.is_empty() {
                if !server.is_empty() && !discover.contains(&server) {
                    discover.push(server);
                }
                continue;
            }
            publish.push((event, relays));
        }
    }
    let covered = covered_capabilities(&updated);
    let mut missing = Vec::new();
    for wake in tokens {
        let capability = wake_capability(wake)?;
        if !covered.iter().any(|item| item == &capability) {
            missing.push(wake.clone());
        }
    }
    let mut terminal = Vec::new();
    if !missing.is_empty() {
        let (extra_jobs, extra_items, extra_discover, extra_terminal) =
            build_trigger_batches(&missing, directories, allow_loopback, now, rediscovery).await?;
        publish.extend(extra_jobs);
        discover.extend(extra_discover);
        terminal.extend(extra_terminal);
        if let Some(items) = updated.as_array_mut() {
            items.extend(extra_items);
        }
    }
    let bytes = serde_json::to_vec(&updated).map_err(|error| error.to_string())?;
    session
        .replace_push_envelope(operation_id, &bytes)
        .map_err(|error| error.to_string())?;
    record_push_targets(&session, scoped.as_mut(), operation_id, updated.as_array().map(Vec::as_slice).unwrap_or(&[]), &terminal)?;
    let trace = persist(&session, scoped)?;
    if !discover.is_empty() && !rediscovery {
        return Ok(PushWork {
            jobs: Vec::new(),
            discover,
            discovery_relays: discovery_relays.to_vec(),
            phase: None,
            trace,
        });
    }
    if publish.is_empty() && tokens.is_empty() {
        return Ok(PushWork { trace, ..empty_push(Some("token_unavailable".into())) });
    }
    Ok(PushWork {
        jobs: publish,
        discover: Vec::new(),
        discovery_relays: discovery_relays.to_vec(),
        phase: None,
        trace,
    })
}

fn covered_capabilities(envelope: &Value) -> Vec<CapabilityId> {
    let mut covered = Vec::new();
    let Some(items) = envelope.as_array() else {
        return covered;
    };
    for item in items {
        let phase = item.get("phase").and_then(|value| value.as_str()).unwrap_or("");
        if phase == "retired" {
            continue;
        }
        if let Ok(capabilities) = item
            .get("capabilities")
            .cloned()
            .map(serde_json::from_value::<Vec<CapabilityId>>)
            .transpose()
        {
            for capability in capabilities.unwrap_or_default() {
                if !covered.iter().any(|item| item == &capability) {
                    covered.push(capability);
                }
            }
        }
    }
    covered
}

fn wake_capability(wake: &StoredWake) -> std::result::Result<CapabilityId, String> {
    let platform = Platform::from_name(&wake.platform)?;
    capability_identity(&TokenRecord {
        group_id_hex: wake.group_id_hex.clone(),
        member_id_hex: wake.member_id_hex.clone(),
        leaf_index: wake.leaf_index,
        platform,
        token_fingerprint: wake.token_fingerprint.clone(),
        server_pubkey_hex: wake.server_pubkey_hex.clone(),
        relay_hint: wake.relay_hint.clone(),
        owner_ts: wake.owner_ts,
        encrypted_token: wake.encrypted_token.clone(),
        owner_sig: wake.owner_sig.clone(),
        removed: wake.removed,
    })
}

#[derive(Clone)]
enum PushTargetEdit {
    Gap { server: String, resolved: bool },
    Target { server: String, event: String, phase: String },
}

fn record_push_targets(
    session: &Session,
    scoped: Option<&mut granular::ScopedPush<'_>>,
    operation_id: &str,
    envelope: &[Value],
    terminal: &[String],
) -> std::result::Result<(), String> {
    let mut changes = Vec::new();
    for item in envelope {
        if let (Some(server), Some(event), Some(phase)) =
            (item["server"].as_str(), item["event"]["id"].as_str(), item["phase"].as_str())
        {
            changes.push(PushTargetEdit::Gap { server: server.into(), resolved: true });
            if matches!(phase, "prepared" | "retired" | "expired") {
                changes.push(PushTargetEdit::Target { server: server.into(), event: event.into(), phase: phase.into() });
            }
        }
    }
    changes.extend(terminal.iter().cloned().map(|server| PushTargetEdit::Gap { server, resolved: false }));
    if scoped.is_some_and(|scope| scope.stage_targets(&changes)) {
        return Ok(());
    }
    for change in changes {
        match change {
            PushTargetEdit::Gap { server, resolved: true } => session.retire_destination_gap(operation_id, &server),
            PushTargetEdit::Gap { server, resolved: false } => session.note_destination_gap(operation_id, &server),
            PushTargetEdit::Target { server, event, phase } => session.record_trigger_target(operation_id, &event, &server, &phase),
        }.map_err(|error| error.to_string())?;
    }
    Ok(())
}

async fn build_trigger_batches(
    tokens: &[StoredWake],
    directories: &[ServerRelays],
    allow_loopback: bool,
    now: u64,
    rediscovery: bool,
) -> std::result::Result<(Vec<(Value, Vec<String>)>, Vec<Value>, Vec<String>, Vec<String>), String> {
    let mut jobs = Vec::new();
    let mut envelope = Vec::new();
    let mut discover = Vec::new();
    let mut terminal = Vec::new();
    let mut grouped: HashMap<String, Vec<(Vec<u8>, CapabilityId)>> = HashMap::new();
    let mut hints: HashMap<String, Vec<String>> = HashMap::new();
    let mut order = Vec::new();
    for wake in tokens {
        let capability = wake_capability(wake)?;
        if !grouped.contains_key(&wake.server_pubkey_hex) {
            order.push(wake.server_pubkey_hex.clone());
        }
        if let Some(hint) = wake.relay_hint.clone() {
            if relay::validate_relay(&hint, allow_loopback).is_ok() {
                let entry = hints.entry(wake.server_pubkey_hex.clone()).or_default();
                if !entry.contains(&hint) {
                    entry.push(hint);
                }
            }
        }
        grouped
            .entry(wake.server_pubkey_hex.clone())
            .or_default()
            .push((wake.encrypted_token.clone(), capability));
    }
    for server in order {
        let mut relays = hints.remove(&server).unwrap_or_default();
        if relays.is_empty() {
            match cached_inbox(directories, &server, now, allow_loopback) {
                Some(found) if !found.is_empty() => relays = found,
                Some(_) => {
                    terminal.push(server);
                    continue;
                }
                None if !rediscovery => {
                    discover.push(server);
                    continue;
                }
                None => {
                    terminal.push(server);
                    continue;
                }
            }
        }
        let batch = grouped.remove(&server).unwrap_or_default();
        let mut offset = 0;
        while offset < batch.len() {
            let end = (offset + 18).min(batch.len());
            let slice = &batch[offset..end];
            let ciphertexts = slice.iter().map(|(token, _)| token.clone()).collect::<Vec<_>>();
            let capabilities = slice
                .iter()
                .map(|(_, capability)| capability.clone())
                .collect::<Vec<_>>();
            let event = notification_gift_wrap(&server, &ciphertexts)
                .await
                .map_err(|error| error.to_string())?;
            let event = serde_json::to_value(&event).map_err(|error| error.to_string())?;
            envelope.push(json!({
                "event": event,
                "relays": relays,
                "server": server,
                "capabilities": capabilities,
                "phase": "prepared"
            }));
            jobs.push((event, relays.clone()));
            offset = end;
        }
    }
    Ok((jobs, envelope, discover, terminal))
}

fn open_committed(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    row: &Row,
) -> std::result::Result<Session, String> {
    if granular::format(row)? { return granular::open(sql, storage_key, project, row); }
    granular::legacy_guard(sql)?;
    let session = Session::open(&storage_key, project, &row.account_hex, &row.sealed)
        .map_err(|error| error.to_string())?;
    let manifest = session.storage().history_manifest().map_err(|error| error.to_string())?
        .ok_or("legacy operation history requires recovery")?;
    if manifest.revision != row.revision as u64 || manifest.writer != row.writer
    {
        return Err("account history integrity check failed".into());
    }
    granular::verify_history_hold(sql)?;
    if parse_floors(&row.floors)? != floor_map(&session)? {
        return Err("epoch floor metadata is corrupt".into());
    }
    hydrate(&session)?;
    sql.protect_in_flight_publications(&session)?;
    Ok(session)
}

fn hydrate(session: &Session) -> std::result::Result<(), String> {
    session
        .storage()
        .enable_incremental_history()
        .map_err(|error| error.to_string())
}

// Keep failed authentication distinct from a failed SQL operation. Only
// a verified inconsistency in committed history can latch the account hold.
enum HistoryReadError {
    Corrupt(&'static str),
    Storage(String),
}

impl HistoryReadError {
    fn storage(error: impl std::fmt::Display) -> Self {
        Self::Storage(error.to_string())
    }

    fn from_granular(error: String) -> Self {
        // The granular reader emits this sentinel only after record validation.
        if error == granular::INTEGRITY {
            Self::Corrupt(granular::INTEGRITY)
        } else {
            Self::Storage(error)
        }
    }
}

impl From<HistoryReadError> for String {
    fn from(error: HistoryReadError) -> Self {
        match error {
            HistoryReadError::Corrupt(reason) => reason.to_owned(),
            HistoryReadError::Storage(reason) => reason,
        }
    }
}

fn guard_history_lookup<T>(
    sql: &AccountSql,
    verified: std::result::Result<T, HistoryReadError>,
) -> std::result::Result<T, String> {
    if matches!(verified, Err(HistoryReadError::Corrupt(_))) {
        hold_history_integrity(sql)?;
    }
    verified.map_err(String::from)
}

fn consult_operation(
    sql: &AccountSql,
    session: &Session,
    project: &str,
    storage_key: &[u8; 32],
    operation_id: &str,
) -> std::result::Result<(), String> {
    let manifest = session.storage().history_manifest().map_err(|error| error.to_string())?
        .unwrap_or_default();
    let found = authoritative_retired_operation(sql, &session.public_key_hex(), project, storage_key, operation_id, &manifest)?;
    session.storage().consult_history(operation_id, found).map_err(|error| error.to_string())
}

fn hold_history_integrity(sql: &AccountSql) -> std::result::Result<(), String> {
    sql.exec("INSERT OR IGNORE INTO marmot_history_bucket VALUES (-1, 'integrity_failure')", None)
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn authoritative_retired_operation(
    sql: &AccountSql, account: &str, project: &str, storage_key: &[u8; 32],
    operation_id: &str, manifest: &HistoryManifest,
) -> std::result::Result<Option<OperationTombstone>, String> {
    match granular::lookup_adaptive(sql, storage_key, project, operation_id)? {
        Some(found) => Ok(found),
        None => guard_history_lookup(sql, verified_operation(sql, account, project, storage_key, operation_id, manifest)),
    }
}

fn verified_operation(
    sql: &AccountSql,
    account: &str,
    project: &str,
    storage_key: &[u8; 32],
    operation_id: &str,
    manifest: &HistoryManifest,
) -> std::result::Result<Option<OperationTombstone>, HistoryReadError> {
    let bucket = history_bucket(sql, manifest, bucket_for(operation_id))?;
    let record = read_operation(sql, operation_id)?;
    match (bucket.get(operation_id), record) {
        (None, None) => Ok(None),
        (Some(digest), Some(record)) if *digest == history_digest(&record) => {
            let stone = serde_json::from_str::<OperationTombstone>(&record)
                .map_err(|_| HistoryReadError::Corrupt("corrupted historical record"))?;
            if stone.alert_id != operation_id {
                return Err(HistoryReadError::Corrupt("historical record is bound to another operation"));
            }
            verify_tombstone(&stone, storage_key, project, account, manifest)
                .map_err(|_| HistoryReadError::Corrupt("corrupted historical record"))?;
            Ok(Some(stone))
        }
        _ => Err(HistoryReadError::Corrupt("historical operation index is incomplete or corrupt")),
    }
}

fn inspect_operation(
    sql: &AccountSql,
    session: &Session,
    project: &str,
    storage_key: &[u8; 32],
    operation: &str,
) -> std::result::Result<Value, String> {
    let manifest = session.storage().history_manifest().map_err(|error| error.to_string())?
        .ok_or("account history integrity check failed")?;
    let retired = authoritative_retired_operation(sql, &session.public_key_hex(), project, storage_key, operation, &manifest)?;
    let active = session.storage().publication(operation).map_err(|error| error.to_string())?;
    let group = active.as_ref().map(|row| row.group_id.clone())
        .or_else(|| retired.as_ref().map(|row| row.group_id.clone()));
    let mut result = if group.is_some() {
        session.storage().consult_history(operation, retired).map_err(|error| error.to_string())?;
        session.project_operation(operation).map_err(|error| error.to_string())?
    } else {
        json!({"admission": "absent"})
    };
    if let Some(group) = group {
        result["admission"] = json!("admitted");
        result["conversationId"] = json!(hex::encode(group.as_slice()));
    }
    result["ok"] = json!(true);
    result["projectId"] = json!(project);
    result["operationId"] = json!(operation);
    result["checkedAt"] = json!(marmot_worker_runtime::clock::unix_ms());
    Ok(result)
}

fn recovery_response(session: &Session, requested_operation: &str, group: &str, welcome_relays: &[String]) -> std::result::Result<Value, String> {
    let binding = session.binding().map_err(|error| error.to_string())?;
    let view = session.conversation_onboarding_view(group).map_err(|error| error.to_string())?;
    let welcome = session
        .storage()
        .welcome_publication_for_group(group)
        .map_err(|error| error.to_string())?;
    let relays = if welcome_relays.is_empty() { &binding.relays } else { welcome_relays };
    let welcome = welcome.as_ref().map(|row| {
        let messages = if row.welcomes.is_empty() { std::slice::from_ref(&row.message) } else { &row.welcomes };
        (row.alert_id.as_str(), row.message_phase.as_str(), messages)
    });
    Ok(recovery_response_view(requested_operation, group, relays, view, welcome))
}

fn recovery_response_view(
    requested_operation: &str,
    group: &str,
    relays: &[String],
    view: Value,
    welcome: Option<(&str, &str, &[TransportMessage])>,
) -> Value {
    let ready = view["conversationReady"] == true;
    let mut body = json!({
        "ok": true,
        "operationId": welcome.map_or(requested_operation, |(id, _, _)| id),
        "requestedOperationId": requested_operation,
        "groupBound": true,
        "groupIdHex": group,
        "groupPersisted": true,
        "onboarding": view,
        "publicationRelays": relays,
        "disposition": if ready { "settled" } else { "reconcile" },
        "settled": ready,
        "phoneDelivery": false
    });
    if let Some((_, phase, messages)) = welcome {
        if !matches!(phase, "relay_accepted" | "rejected") {
            body["welcomes"] = json!(messages);
        }
        body["messagePhase"] = json!(phase);
        body["messageState"] = json!(phase);
    } else {
        body["completion"] = json!("unknown");
        body["error"] = json!("onboarding_completion_unknown");
    }
    body
}

async fn admit_inboxes(
    sql: &AccountSql,
    storage_key: [u8; 32],
    project: &str,
    servers: &[String],
    events: Vec<Value>,
    allow_loopback: bool,
) -> std::result::Result<(), String> {
    let row = load(sql)?.ok_or("account is not initialized")?;
    if granular::retained_runtime(&row, allow_loopback) {
        let scope = granular::ScopedAccount::open_operational(sql, storage_key, project, &row, allow_loopback)?
            .ok_or("scoped inbox update is unavailable")?;
        return scope.update_retained_inboxes(servers, events, allow_loopback).await;
    }
    let mut scoped = granular::ScopedAccount::open(sql, storage_key, project, &row)?;
    let session = match scoped.as_mut() {
        Some(scope) => scope.protocol()?,
        None => open_committed(sql, storage_key, project, &row)?,
    };
    apply_inboxes(&session, servers, events, allow_loopback)?;
    if let Some(scope) = scoped {
        scope.commit_protocol(&session)?;
    } else {
        persist_session(sql, storage_key, project, &session, row.revision as u64)?;
    }
    Ok(())
}

fn apply_inboxes(session: &Session, servers: &[String], events: Vec<Value>, allow_loopback: bool) -> std::result::Result<(), String> {
    let now = js_sys::Date::now() as u64;
    let mut directories = session.storage().server_relays().map_err(|error| error.to_string())?;
    for server in servers {
        directories.retain(|item| item.server_pubkey_hex != *server);
        match inbox::select_inbox(&events, server, allow_loopback) {
            InboxChoice::Relays { relays, .. } => directories.push(ServerRelays {
                server_pubkey_hex: server.clone(),
                relays,
                observed_at_ms: now,
                negative: false,
            }),
            InboxChoice::Negative => directories.push(ServerRelays {
                server_pubkey_hex: server.clone(),
                relays: Vec::new(),
                observed_at_ms: now,
                negative: true,
            }),
        }
    }
    session
        .storage()
        .put_server_relays(directories)
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn read_operation(sql: &AccountSql, alert_id: &str) -> std::result::Result<Option<String>, HistoryReadError> {
    let cursor = sql
        .exec("SELECT record FROM marmot_operation WHERE alert_id = ?", vec![alert_id.into()])
        .map_err(HistoryReadError::storage)?;
    cursor.raw().next().map(|values| {
        let values = values.map_err(HistoryReadError::storage)?;
        let malformed = || HistoryReadError::Corrupt("corrupted historical record");
        sql_string(values.first().ok_or_else(malformed)?).map_err(|_| malformed())
    }).transpose()
}

fn bucket_for(operation_id: &str) -> u8 {
    Sha256::digest(operation_id.as_bytes())[0]
}

fn history_digest(record: &str) -> String {
    hex::encode(Sha256::digest(record.as_bytes()))
}

fn history_bucket(
    sql: &AccountSql, manifest: &HistoryManifest, bucket: u8,
) -> std::result::Result<BTreeMap<String, String>, HistoryReadError> {
    let cursor = sql.exec(
        "SELECT entries FROM marmot_history_bucket WHERE bucket = ?",
        vec![(bucket as i64).into()],
    ).map_err(HistoryReadError::storage)?;
    let row = cursor.raw().next().transpose().map_err(HistoryReadError::storage)?;
    match (manifest.buckets.get(&bucket), row) {
        (None, None) => Ok(BTreeMap::new()),
        (Some(expected), Some(row)) => {
            let malformed = || HistoryReadError::Corrupt("history bucket is malformed");
            let entries = sql_string(row.first().ok_or_else(malformed)?).map_err(|_| malformed())?;
            if history_digest(&entries) != *expected {
                return Err(HistoryReadError::Corrupt("history bucket commitment mismatch"));
            }
            let entries: BTreeMap<String, String> = serde_json::from_str(&entries)
                .map_err(|_| malformed())?;
            if entries.len() > MAX_HISTORY_BUCKET {
                return Err(HistoryReadError::Corrupt("history bucket exceeds capacity"));
            }
            Ok(entries)
        }
        _ => Err(HistoryReadError::Corrupt("history bucket missing or uncommitted")),
    }
}

fn count_operations(sql: &AccountSql) -> std::result::Result<i64, String> {
    let cursor = sql
        .exec("SELECT COUNT(*) FROM marmot_operation", None)
        .map_err(|error| error.to_string())?;
    let mut raw = cursor.raw();
    let Some(values) = raw.next() else {
        return Ok(0);
    };
    let values = values.map_err(|error| error.to_string())?;
    sql_i64(values.first().ok_or("operation count is missing")?)
}

fn write_pending_operations(
    sql: &AccountSql, stones: &[OperationTombstone], manifest: &mut HistoryManifest,
) -> std::result::Result<usize, HistoryReadError> {
    let mut peak = 0;
    for stone in stones {
        let bucket = bucket_for(&stone.alert_id);
        let mut entries = history_bucket(sql, manifest, bucket)?;
        if entries.len() >= MAX_HISTORY_BUCKET {
            return Err(HistoryReadError::Storage("history capacity exhausted".into()));
        }
        let record = serde_json::to_string(stone).map_err(HistoryReadError::storage)?;
        if entries.insert(stone.alert_id.clone(), history_digest(&record)).is_some() {
            return Err(HistoryReadError::Storage("operation already retired".into()));
        }
        sql.exec(
            "INSERT INTO marmot_operation (alert_id, record) VALUES (?, ?)",
            vec![stone.alert_id.clone().into(), record.into()],
        ).map_err(HistoryReadError::storage)?;
        peak = peak.max(entries.len());
        let serialized = serde_json::to_string(&entries).map_err(HistoryReadError::storage)?;
        manifest.buckets.insert(bucket, history_digest(&serialized));
        sql.exec(
            "INSERT INTO marmot_history_bucket (bucket, entries) VALUES (?, ?)
             ON CONFLICT(bucket) DO UPDATE SET entries = excluded.entries",
            vec![(bucket as i64).into(), serialized.into()],
        ).map_err(HistoryReadError::storage)?;
    }
    Ok(peak)
}

async fn read_limited(req: &mut Request) -> Result<Vec<u8>> {
    use futures_util::StreamExt;
    let mut stream = req.stream()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| Error::RustError(error.to_string()))?;
        if bytes.len().saturating_add(chunk.len()) > MAX_BODY {
            return Err(Error::RustError("request body is too large".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn retired_outcome(session: &Session, operation: &str) -> std::result::Result<Value, String> {
    let stone = session
        .storage()
        .tombstone(operation)
        .map_err(|error| error.to_string())?
        .ok_or("retired operation has no record")?;
    Ok(retired_outcome_fact(&stone))
}

fn retired_outcome_fact(stone: &OperationTombstone) -> Value {
    outcome(
        &stone.alert_id,
        &stone.message_phase,
        Some(stone.message_event_id.clone()),
        &stone.push_phase,
        stone.push_event_id.clone(),
        "retired",
        true,
        json!({"retired": true, "resubmittable": false}),
    )
}

fn with_counters(extra: Value, message_attempts: u64, push_attempts: u64, started_at_ms: u64) -> Value {
    let mut extra = extra;
    if let Some(map) = extra.as_object_mut() {
        map.insert("messageAttempts".into(), json!(message_attempts));
        map.insert("pushAttempts".into(), json!(push_attempts));
        map.insert(
            "operationAgeMs".into(),
            json!(marmot_worker_runtime::clock::unix_ms().saturating_sub(started_at_ms)),
        );
    }
    extra
}

fn outcome(
    operation_id: &str,
    message_phase: &str,
    message_event_id: Option<String>,
    push_phase: &str,
    push_event_id: Option<String>,
    evidence: &str,
    settled: bool,
    extra: Value,
) -> Value {
    let mut body = json!({
        "ok": true,
        "operationId": operation_id,
        "messagePhase": message_phase,
        "messageEventId": message_event_id,
        "pushPhase": push_phase,
        "pushEventId": push_event_id,
        "evidence": evidence,
        "error": null,
        "settled": settled,
        "messageState": message_phase,
        "pushState": push_phase,
        "disposition": if settled { "settled" } else { "reconcile" },
        "retryAtMs": if settled { 0 } else { 15_000 },
        "reconcileAfterMs": if settled { 0 } else { 15_000 },
        "phoneDelivery": false,
        "messageAttempts": 1,
        "pushAttempts": 0
    });
    if let (Some(map), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            map.insert(key.clone(), value.clone());
        }
    }
    body
}

fn status(sql: &AccountSql, storage_key: [u8; 32], project: &str, _command: &Command) -> std::result::Result<Value, String> {
    let Some(row) = load(sql)? else {
        return Ok(json!({
            "ready": false,
            "revision": null,
            "pubkey": null,
            "groups": 0,
            "databaseBytes": sql.database_bytes()?,
            "historicalOperations": 0,
            "historicalCapacityRemaining": 4096
        }));
    };
    #[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
    if granular::retained_runtime(&row, false) {
        let readiness = granular::readiness(sql, storage_key, project, &row, _command, false)?
            .ok_or("retained account readiness is unavailable")?;
        let (state, runnable) = granular::retained_sync_metadata(sql, storage_key, project, &row, _command)?;
        let capacity = &readiness["storageCapacity"];
        return Ok(json!({
            "ready": true,
            "revision": row.revision,
            "pubkey": readiness["pubkey"],
            "groups": state.groups.len(),
            "projectId": readiness["projectId"],
            "recipient": readiness["recipient"],
            "onboarding": readiness["onboarding"],
            "historicalOperations": capacity["authenticatedHistory"]["facts"],
            "historicalCapacityRemaining": null,
            "authenticatedHistory": capacity["authenticatedHistory"],
            "databaseBytes": capacity["sqliteDatabaseBytes"],
            "storageFormat": readiness["storageFormat"],
            "storageFormatVersion": readiness["storageFormatVersion"],
            "storageCapacity": capacity,
            "recoveryRunnable": runnable
        }));
    }
    let (session, onboarding) = if let Some(mut scope) = granular::ScopedAccount::open(sql, storage_key, project, &row)? {
        let session = scope.protocol()?;
        let onboarding = scope.onboarding(&session)?;
        (session, onboarding)
    } else {
        let session = open_committed(sql, storage_key, project, &row)?;
        let onboarding = session.onboarding_view().map_err(|error| error.to_string())?;
        (session, onboarding)
    };
    let groups = session.storage().list_groups().map_err(|error| error.to_string())?.len();
    let binding = session.binding().map_err(|error| error.to_string())?;
    let (_used, remaining) = session.storage().tombstone_status().map_err(|error| error.to_string())?;
    let adaptive = granular::history_status(sql, &storage_key, project, &row)?;
    let historical = match &adaptive {
        Some(history) => history["facts"].clone(),
        None => json!(count_operations(sql)?),
    };
    Ok(json!({
        "ready": true,
        "revision": row.revision,
        "pubkey": session.public_key_hex(),
        "groups": groups,
        "projectId": binding.project_id,
        "recipient": binding.recipient_hex,
        "onboarding": onboarding,
        "historicalOperations": historical,
        "historicalCapacityRemaining": (adaptive.is_none()).then_some(remaining),
        "authenticatedHistory": adaptive,
        "decodedProtocolBytes": granular::is_granular(&row).then(|| session.committed_plain_bytes()).flatten(),
        "databaseBytes": sql.database_bytes()?
    }))
}

fn cas_self_test(sql: &AccountSql) -> std::result::Result<Value, String> {
    let Some(row) = load(sql)? else {
        return Err("account is not initialized".into());
    };
    let next = row.revision + 1;
    let mut outcome = None;
    let result = sql.transaction(|| {
        let first = sql.exec(
            "UPDATE marmot_account SET revision = ?, writer = ? WHERE id = ? AND revision = ?",
            vec![next.into(), "winner".into(), ACCOUNT.into(), row.revision.into()],
        ).map_err(|error| error.to_string())?.rows_written();
        let second = sql.exec(
            "UPDATE marmot_account SET revision = ?, writer = ? WHERE id = ? AND revision = ?",
            vec![next.into(), "loser".into(), ACCOUNT.into(), row.revision.into()],
        ).map_err(|error| error.to_string())?.rows_written();
        let stored = load(sql)?.ok_or("account disappeared")?;
        outcome = Some(json!({
            "firstRows": first, "secondRows": second,
            "winner": commit_won(first, &stored.writer, "winner"),
            "loserWon": commit_won(second, &stored.writer, "loser"),
        }));
        Err("rollback_cas_test".into())
    });
    match result {
        Err(error) if error == "rollback_cas_test" => outcome.ok_or(error),
        Err(error) => Err(error),
        Ok(()) => Err("test transaction committed".into()),
    }
}

fn stale_write(sql: &AccountSql) -> std::result::Result<Value, String> {
    let cursor = sql
        .exec(
            "UPDATE marmot_account SET writer = ? WHERE id = ? AND revision = ?",
            vec!["stale".into(), ACCOUNT.into(), 0i64.into()],
        )
        .map_err(|error| error.to_string())?;
    if commit_won(cursor.rows_written(), "stale", "stale") {
        return Err("stale writer was accepted".into());
    }
    Ok(json!({
        "accepted": false,
        "rows": cursor.rows_written(),
        "ciphertext": null
    }))
}

fn advance(session: &Session, loaded: Option<u64>) -> std::result::Result<u64, String> {
    session.storage().revision_after(loaded.unwrap_or(0)).map_err(|error| error.to_string())
}

fn remember_consistent(session: &Session) -> std::result::Result<(), String> {
    for group_id in session.storage().list_groups().map_err(|error| error.to_string())? {
        let epoch = session
            .storage()
            .get_group(&group_id)
            .map_err(|error| error.to_string())?
            .epoch
            .0;
        let floor = session
            .storage()
            .epoch_floor(&group_id)
            .map_err(|error| error.to_string())?;
        if epoch < floor {
            return Err("refusing to persist an earlier MLS epoch".into());
        }
    }
    Ok(())
}

fn floor_map(session: &Session) -> std::result::Result<HashMap<String, u64>, String> {
    let mut floors = HashMap::new();
    for group_id in session.storage().list_groups().map_err(|error| error.to_string())? {
        let epoch = session
            .storage()
            .epoch_floor(&group_id)
            .map_err(|error| error.to_string())?;
        floors.insert(hex::encode(group_id.as_slice()), epoch);
    }
    Ok(floors)
}

fn parse_floors(value: &str) -> std::result::Result<HashMap<String, u64>, String> {
    serde_json::from_str(value).map_err(|_| "epoch floor metadata is corrupt".to_owned())
}

fn load(sql: &AccountSql) -> std::result::Result<Option<Row>, String> {
    load_account_row(sql, true)
}

fn load_account_row(sql: &AccountSql, full: bool) -> std::result::Result<Option<Row>, String> {
    let query = if full {
        "SELECT revision, writer, account_hex, floors, sealed FROM marmot_account WHERE id = ?"
    } else {
        "SELECT revision, writer, account_hex, floors, substr(sealed,1,4) FROM marmot_account WHERE id = ?"
    };
    let cursor = sql
        .exec(
            query,
            vec![ACCOUNT.into()],
        )
        .map_err(|error| error.to_string())?;
    let mut raw = cursor.raw();
    let Some(values) = raw.next() else {
        return Ok(None);
    };
    let values = values.map_err(|error| error.to_string())?;
    if values.len() != 5 {
        return Err("account row is malformed".into());
    }
    Ok(Some(Row {
        revision: sql_i64(&values[0])?,
        writer: sql_string(&values[1])?,
        account_hex: sql_string(&values[2])?,
        floors: sql_string(&values[3])?,
        sealed: sql_blob(&values[4])?,
    }))
}

fn sql_i64(value: &SqlStorageValue) -> std::result::Result<i64, String> {
    match value {
        SqlStorageValue::Integer(value) => Ok(*value),
        SqlStorageValue::Float(value) => Ok(*value as i64),
        _ => Err("sql integer is malformed".into()),
    }
}

fn sql_string(value: &SqlStorageValue) -> std::result::Result<String, String> {
    match value {
        SqlStorageValue::String(value) => Ok(value.clone()),
        _ => Err("sql text is malformed".into()),
    }
}

fn sql_blob(value: &SqlStorageValue) -> std::result::Result<Vec<u8>, String> {
    match value {
        SqlStorageValue::Blob(value) => Ok(value.clone()),
        _ => Err("sql blob is malformed".into()),
    }
}

fn store(
    sql: &AccountSql,
    expected: Option<u64>,
    revision: u64,
    writer: &str,
    account_hex: &str,
    floors: &HashMap<String, u64>,
    sealed: &[u8],
) -> std::result::Result<(), String> {
    if sealed.len() > MAX_SEALED_ACCOUNT_BYTES {
        return Err("sealed account capacity exhausted".into());
    }
    if revision == 0 {
        return Err("sealed account is not a valid committed revision".into());
    }
    let floors_json = serde_json::to_string(floors).map_err(|error| error.to_string())?;
    let cursor = match expected {
        None => sql.exec(
            "INSERT INTO marmot_account (id, revision, writer, account_hex, floors, sealed) VALUES (?, ?, ?, ?, ?, ?)",
            vec![
                ACCOUNT.into(),
                (revision as i64).into(),
                writer.into(),
                account_hex.into(),
                floors_json.into(),
                sealed.to_vec().into(),
            ],
        ),
        Some(expected) => sql.exec(
            "UPDATE marmot_account SET revision = ?, writer = ?, account_hex = ?, floors = ?, sealed = ? WHERE id = ? AND revision = ?",
            vec![
                (revision as i64).into(),
                writer.into(),
                account_hex.into(),
                floors_json.into(),
                sealed.to_vec().into(),
                ACCOUNT.into(),
                (expected as i64).into(),
            ],
        ),
    }
    .map_err(|error| error.to_string())?;
    let stored = load(sql)?.ok_or("account row is missing after write")?;
    if !commit_won(cursor.rows_written(), &stored.writer, writer) || stored.revision as u64 != revision {
        return Err("revision_conflict".into());
    }
    Ok(())
}

fn decode_members(members: &[MemberPackage]) -> std::result::Result<Vec<KeyPackage>, String> {
    members
        .iter()
        .map(|member| {
            let bytes = hex::decode(&member.bytes_hex).map_err(|_| "member key package is not hex".to_owned())?;
            if bytes.len() > 64 * 1024 {
                return Err("member key package is too large".into());
            }
            let mut package = KeyPackage::new(bytes);
            if member.protocol_profile.as_deref() == Some("current") {
                package = package.with_protocol_profile(cgka_traits::group::ProtocolProfile::Current);
            }
            if let Some(event_id) = &member.event_id_hex {
                let bytes = hex::decode(event_id).map_err(|_| "key package event id is not hex".to_owned())?;
                package.source = Some(KeyPackageSource {
                    event_id: MessageId::new(bytes),
                });
            }
            Ok(package)
        })
        .collect()
}

fn decode_group(value: Option<String>) -> std::result::Result<GroupId, String> {
    let hex_id = value.ok_or("groupIdHex is required")?;
    let bytes = hex::decode(hex_id).map_err(|_| "group id is not hex".to_owned())?;
    if bytes.len() > 64 {
        return Err("group id is too long".into());
    }
    Ok(GroupId::new(bytes))
}

fn decode_message(value: Option<Value>) -> std::result::Result<TransportMessage, String> {
    let value = value.ok_or("transport message is required")?;
    let encoded = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
    if encoded.len() > MAX_BODY {
        return Err("transport message is too large".into());
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

fn writer_id() -> std::result::Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).map_err(|_| "randomness failed".to_owned())?;
    Ok(hex::encode(bytes))
}

fn parse_key(value: &str) -> Option<[u8; 32]> {
    let bytes = hex::decode(value.trim()).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    bytes.try_into().ok()
}

fn parse_secret(value: &str) -> std::result::Result<[u8; 32], String> {
    parse_key(value).ok_or_else(|| "sender secret must be 32 bytes of hex".into())
}

fn authorized(header: Option<String>, token: &str) -> bool {
    let Some(header) = header else {
        return false;
    };
    let Some(presented) = header.strip_prefix("Bearer ") else {
        return false;
    };
    if presented.len() != token.len() || token.is_empty() {
        return false;
    }
    presented
        .bytes()
        .zip(token.bytes())
        .fold(0u8, |diff, (left, right)| diff | (left ^ right))
        == 0
}

fn is_loopback_host(url: &url::Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1") | Some("localhost") | Some("[::1]"))
}

fn query_value(url: &url::Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.to_string())
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == ':')
}

fn sanitize(error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    if lower.contains("nsec") || lower.contains("bearer") || lower.contains("token") {
        return "marmot_error".into();
    }
    if error.chars().count() > 180 {
        return "marmot_error".into();
    }
    error.to_owned()
}

#[event(fetch)]
async fn main(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let url = req.url()?;
    if !matches!(url.path(), "/marmot" | "/marmot/persistence-activation") {
        return Response::error("not found", 404);
    }
    let sender = query_value(&url, "sender").unwrap_or_default();
    if !valid_name(&sender) {
        return Response::error("sender name is invalid", 400);
    }
    let namespace = env.durable_object("MARMOT_SENDER")?;
    let stub = namespace.id_from_name(&sender)?.get_stub()?;
    stub.fetch_with_request(req).await
}
