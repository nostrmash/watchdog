//! Plans and execution for a dedicated hosted instance.
//!
//! A plan names resources and issued credential ids. It does not contain key
//! material. `apply_provision` is the dry run and creates nothing. Execution
//! goes through an account the caller supplies. A name or id of the internal
//! production installation is refused before a create or a delete. A Marmot
//! conversation is not portable, and a stale cryptographic snapshot is not
//! restored.

use crate::catalog::{validate_catalog, CatalogTrust, Runtime};
use crate::operator::is_operator_layer;
use crate::redact::{contains_credential, sanitize_text};
use crate::url_policy::{assert_probe_url, UrlPolicy};

/// Caps for one customer instance. They are tighter than a trusted install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostedLimits {
    pub max_monitors: usize,
    pub min_interval_seconds: i64,
    pub max_request_bytes: usize,
    pub max_response_bytes: usize,
    pub max_concurrency: u32,
    pub max_notification_fanout: usize,
    pub retention_days: u32,
    pub max_customers: usize,
}

pub const LIMITS: HostedLimits = HostedLimits {
    max_monitors: 20,
    min_interval_seconds: 60,
    max_request_bytes: 0,
    max_response_bytes: 262_144,
    max_concurrency: 2,
    max_notification_fanout: 3,
    retention_days: 14,
    max_customers: 5,
};

/// Kinds a hosted catalog may name. TCP, DNS, certificate expiry, relays, and
/// Blossom stay off until a hosted instance can restrict them.
pub fn kind_allowed(kind: &str) -> bool {
    matches!(kind, "http" | "http_json" | "signed_heartbeat")
}

pub fn request_body_allowed(bytes: usize) -> bool {
    // The hosted cap is an empty body.
    bytes == LIMITS.max_request_bytes
}

pub fn admit_probe(in_flight: u32) -> Result<(), &'static str> {
    if in_flight >= LIMITS.max_concurrency {
        Err("a hosted instance is already running its probe cap")
    } else {
        Ok(())
    }
}

/// What an issued id is allowed to be used as. A match is an allowlist hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialPurpose {
    Sender,
    Probe,
    Email,
    Telegram,
    Target,
    Enable,
}

impl CredentialPurpose {
    /// `nostr_sender` is the catalog-book name for a sender.
    pub fn parse(label: &str) -> Option<Self> {
        Some(match label {
            "sender" | "nostr_sender" => Self::Sender,
            "probe" => Self::Probe,
            "email" => Self::Email,
            "telegram" => Self::Telegram,
            "target" => Self::Target,
            "enable" => Self::Enable,
            _ => return None,
        })
    }
}

/// One issued credential. An id in this list is not permission to use it for
/// a different purpose, project, or destination. `project_id` is one project
/// or `*` when the instance scope was written explicitly. A probe grant's
/// `destination` is the target id it may be sent to. `usable` is false after
/// revocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuedGrant {
    pub id: String,
    pub purpose: CredentialPurpose,
    pub project_id: String,
    pub destination: String,
    pub usable: bool,
}

impl IssuedGrant {
    /// Whether this grant may be used for `purpose` on `project`.
    ///
    /// A probe grant matches only `destination`, which is the target id the
    /// token is allowed to accompany. An empty project is not instance-wide.
    pub fn allows(
        &self,
        purpose: CredentialPurpose,
        project: &str,
        destination: Option<&str>,
    ) -> Result<(), &'static str> {
        if !self.usable {
            return Err("credential is not usable");
        }
        if self.purpose != purpose {
            return Err("credential_purpose_mismatch");
        }
        if self.project_id.is_empty() {
            return Err("credential_scope_unbounded");
        }
        if self.project_id != "*" && self.project_id != project {
            return Err("credential_project_mismatch");
        }
        if self.purpose == CredentialPurpose::Probe {
            self.destination_ok(destination)
        } else {
            Ok(())
        }
    }

    /// Purpose, revocation, and destination. The caller already checked the project.
    pub fn destination_ok(&self, destination: Option<&str>) -> Result<(), &'static str> {
        if !self.usable {
            return Err("credential is not usable");
        }
        if self.purpose != CredentialPurpose::Probe {
            return Err("credential_purpose_mismatch");
        }
        if self.destination.is_empty() {
            return Err("credential_destination_missing");
        }
        match destination {
            Some(destination) if destination == self.destination => Ok(()),
            _ => Err("credential_destination_mismatch"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuedCredential {
    pub id: String,
    pub purpose: CredentialPurpose,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProvisionPlan {
    pub customer_id: String,
    pub worker_name: String,
    pub d1_name: String,
    pub marmot_namespace: String,
    pub credentials: Vec<IssuedCredential>,
    pub limits: &'static HostedLimits,
    pub private_network: bool,
    pub hosted_instance: bool,
    pub creates_resources: bool,
    pub invited: bool,
    pub terms: &'static str,
}

pub const TERMS: &str = "A hosted instance shares the Cloudflare account. The operator can see monitoring targets, alert text, history, managed sender keys, and integration credentials. Encrypted delivery does not make that invisible. Self-hosting is the sovereignty option. This service is not trustless. There is no billing.";

/// Names one dedicated stack. The ids are slots. No key material is created.
pub fn plan_provision(customer_id: &str, display_name: &str) -> Result<ProvisionPlan, String> {
    let customer_id = customer_id.trim();
    if !customer_ok(customer_id) {
        return Err("customer id is not usable for a dedicated instance".into());
    }
    if display_name.trim().is_empty()
        || display_name.chars().count() > 80
        || display_name.chars().any(char::is_control)
    {
        return Err("customer name is invalid".into());
    }
    let id = |purpose: CredentialPurpose, tag: &str| IssuedCredential {
        id: format!("cred-{tag}-{customer_id}"),
        purpose,
    };
    Ok(ProvisionPlan {
        customer_id: customer_id.to_string(),
        worker_name: format!("watchdog-{customer_id}"),
        d1_name: format!("watchdog-{customer_id}-db"),
        marmot_namespace: format!("watchdog-{customer_id}-marmot"),
        credentials: vec![
            id(CredentialPurpose::Sender, "sender"),
            id(CredentialPurpose::Enable, "enable"),
            id(CredentialPurpose::Target, "target"),
            id(CredentialPurpose::Probe, "probe"),
        ],
        limits: &LIMITS,
        private_network: false,
        hosted_instance: true,
        creates_resources: false,
        invited: false,
        terms: TERMS,
    })
}

pub fn plan_assisted_beta(customer_ids: &[&str]) -> Result<Vec<ProvisionPlan>, String> {
    if customer_ids.is_empty() || customer_ids.len() > LIMITS.max_customers {
        return Err("the assisted beta is at most five dedicated instances".into());
    }
    let mut plans = Vec::with_capacity(customer_ids.len());
    for id in customer_ids {
        let plan = plan_provision(id, "Assisted beta")?;
        if plans
            .iter()
            .any(|other: &ProvisionPlan| other.customer_id == plan.customer_id)
        {
            return Err("a customer id is repeated".into());
        }
        plans.push(plan);
    }
    Ok(plans)
}

/// Refuses to create paid or named Cloudflare resources.
pub fn apply_provision(plan: &ProvisionPlan) -> Result<(), String> {
    let _ = plan;
    Err("dry run does not create Cloudflare resources".into())
}

/// A customer document may name only ids issued to that instance, in the slot
/// that matches the credential's purpose. An operator layer is refused.
pub fn validate_customer_catalog(plan: &ProvisionPlan, document: &str) -> Result<(), String> {
    if is_operator_layer(document) {
        return Err("a hosted instance does not accept an operator layer".into());
    }
    let target = plan
        .credentials
        .iter()
        .find(|item| item.purpose == CredentialPurpose::Target)
        .map(|item| item.id.clone())
        .unwrap_or_default();
    let grants: Vec<IssuedGrant> = plan
        .credentials
        .iter()
        .map(|item| IssuedGrant {
            id: item.id.clone(),
            purpose: item.purpose,
            // The plan names slots for one instance. `*` is that scope.
            project_id: "*".to_string(),
            destination: if item.purpose == CredentialPurpose::Probe {
                target.clone()
            } else {
                String::new()
            },
            usable: true,
        })
        .collect();
    validate_catalog(
        document,
        Runtime::Cloudflare,
        CatalogTrust::Hosted { grants: &grants },
    )?;
    let value: serde_json::Value =
        serde_json::from_str(document).map_err(|_| "customer catalog is not JSON".to_string())?;
    for project in value
        .get("projects")
        .and_then(|item| item.as_array())
        .ok_or_else(|| "customer catalog has no projects".to_string())?
    {
        let sender = project
            .get("senderSecret")
            .and_then(|item| item.as_str())
            .unwrap_or("");
        if !slot_allows(plan, sender, CredentialPurpose::Sender) {
            return Err("sender secret is not an issued sender credential".into());
        }
    }
    for monitor in value
        .get("monitors")
        .and_then(|item| item.as_array())
        .ok_or_else(|| "customer catalog has no monitors".to_string())?
    {
        let kind = monitor
            .get("kind")
            .and_then(|item| item.as_str())
            .unwrap_or("");
        if !kind_allowed(kind) {
            return Err(format!(
                "monitor uses {kind}, which a hosted instance cannot restrict yet"
            ));
        }
        let enable = monitor
            .get("enableVar")
            .and_then(|item| item.as_str())
            .unwrap_or("");
        if !slot_allows(plan, enable, CredentialPurpose::Enable) {
            return Err("enable binding is not an issued enable credential".into());
        }
        if let Some(http) = monitor.get("http") {
            let url = http
                .get("urlVar")
                .and_then(|item| item.as_str())
                .unwrap_or("");
            if !slot_allows(plan, url, CredentialPurpose::Target) {
                return Err("url binding is not an issued target credential".into());
            }
            if let Some(bearer) = http.get("bearerSecret").and_then(|item| item.as_str()) {
                if !slot_allows(plan, bearer, CredentialPurpose::Probe) {
                    return Err("bearer is not an issued probe credential".into());
                }
            }
        }
    }
    Ok(())
}

fn slot_allows(plan: &ProvisionPlan, id: &str, purpose: CredentialPurpose) -> bool {
    plan.credentials
        .iter()
        .any(|item| item.id == id && item.purpose == purpose)
}

/// Counts a representative instance from its caps. This is not an invoice and
/// it does not treat a free tier as the cost of five customers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalCost {
    pub checks_per_day: u64,
    pub notification_upper_bound_per_day: u64,
    pub check_rows_at_retention: u64,
}

pub fn local_cost(monitors: u64, interval_seconds: u64, fanout: u64) -> Result<LocalCost, String> {
    if monitors == 0 || monitors > LIMITS.max_monitors as u64 {
        return Err("monitor count is outside the hosted cap".into());
    }
    if interval_seconds < LIMITS.min_interval_seconds as u64 {
        return Err("check frequency is outside the hosted cap".into());
    }
    if fanout == 0 || fanout > LIMITS.max_notification_fanout as u64 {
        return Err("notification fanout is outside the hosted cap".into());
    }
    let checks_per_day = monitors.saturating_mul(86_400 / interval_seconds);
    Ok(LocalCost {
        checks_per_day,
        notification_upper_bound_per_day: checks_per_day.saturating_mul(fanout),
        check_rows_at_retention: checks_per_day.saturating_mul(u64::from(LIMITS.retention_days)),
    })
}

pub fn five_customer_lower_bound(one: LocalCost) -> LocalCost {
    LocalCost {
        checks_per_day: one
            .checks_per_day
            .saturating_mul(LIMITS.max_customers as u64),
        notification_upper_bound_per_day: one
            .notification_upper_bound_per_day
            .saturating_mul(LIMITS.max_customers as u64),
        check_rows_at_retention: one
            .check_rows_at_retention
            .saturating_mul(LIMITS.max_customers as u64),
    }
}

/// One recorded sample for a single instance. The unit belongs to the
/// dimension: a count for the sampled day, or a size at sample time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaDimension {
    WorkerInvocations,
    CpuMs,
    D1Reads,
    D1Writes,
    IndexBytes,
    DurableObjectRequests,
    MarmotSync,
    SealedSnapshotBytes,
    LogEvents,
    AccountLimits,
}

const QUOTA_DIMENSIONS: &[QuotaDimension] = &[
    QuotaDimension::WorkerInvocations,
    QuotaDimension::CpuMs,
    QuotaDimension::D1Reads,
    QuotaDimension::D1Writes,
    QuotaDimension::IndexBytes,
    QuotaDimension::DurableObjectRequests,
    QuotaDimension::MarmotSync,
    QuotaDimension::SealedSnapshotBytes,
    QuotaDimension::LogEvents,
    QuotaDimension::AccountLimits,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuotaSample {
    pub dimension: QuotaDimension,
    pub one_instance: u64,
}

/// Counts supplied by the caller. Nothing here queries Cloudflare.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotaFixture {
    pub monitors: u64,
    pub interval_seconds: u64,
    pub fanout: u64,
    pub samples: Vec<QuotaSample>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScaledSample {
    pub dimension: QuotaDimension,
    pub one_instance: u64,
    pub five_instances: u64,
}

/// Check and retention totals come from [`local_cost`]. Other dimensions are
/// copied from the fixture and scaled by the customer cap. An omitted
/// dimension stays unmeasured. `invoice` is never set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotaEstimate {
    pub checks_per_day: u64,
    pub five_customer_checks_per_day: u64,
    pub notification_upper_bound_per_day: u64,
    pub five_customer_notification_upper_bound_per_day: u64,
    pub retention_rows: u64,
    pub five_customer_retention_rows: u64,
    pub measured: Vec<ScaledSample>,
    pub unmeasured: Vec<QuotaDimension>,
    pub invoice: bool,
    pub source: &'static str,
}

pub fn estimate_quota(fixture: &QuotaFixture) -> Result<QuotaEstimate, String> {
    let one = local_cost(fixture.monitors, fixture.interval_seconds, fixture.fanout)?;
    let five = five_customer_lower_bound(one);
    let mut measured = Vec::with_capacity(fixture.samples.len());
    for sample in &fixture.samples {
        if measured
            .iter()
            .any(|row: &ScaledSample| row.dimension == sample.dimension)
        {
            return Err("quota dimension is repeated".into());
        }
        measured.push(ScaledSample {
            dimension: sample.dimension,
            one_instance: sample.one_instance,
            five_instances: sample
                .one_instance
                .saturating_mul(LIMITS.max_customers as u64),
        });
    }
    let unmeasured = QUOTA_DIMENSIONS
        .iter()
        .copied()
        .filter(|dimension| !measured.iter().any(|row| row.dimension == *dimension))
        .collect();
    Ok(QuotaEstimate {
        checks_per_day: one.checks_per_day,
        five_customer_checks_per_day: five.checks_per_day,
        notification_upper_bound_per_day: one.notification_upper_bound_per_day,
        five_customer_notification_upper_bound_per_day: five.notification_upper_bound_per_day,
        retention_rows: one.check_rows_at_retention,
        five_customer_retention_rows: five.check_rows_at_retention,
        measured,
        unmeasured,
        invoice: false,
        source: "fixture",
    })
}

/// Migrations the binary knows, in order. Applied ids must be a prefix.
/// Anything the binary does not list is refused.
pub fn plan_upgrade(applied: &[&str], binary: &[&str]) -> Result<Vec<String>, String> {
    if applied.len() > binary.len() || applied.iter().zip(binary).any(|(have, want)| have != want) {
        return Err("schema_unsupported".into());
    }
    Ok(binary[applied.len()..]
        .iter()
        .map(|id| (*id).to_string())
        .collect())
}

/// A hosted upgrade check. Pending ids are names only. The check does not
/// apply SQL, and it does not copy a cryptographic snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeCheck {
    pub pending: Vec<String>,
    pub applies: bool,
    pub restores_cryptographic_state: bool,
}

pub fn check_upgrade(
    applied: &[&str],
    binary: &[&str],
    restore_snapshot: bool,
) -> Result<UpgradeCheck, String> {
    if restore_snapshot {
        return Err("A stale cryptographic snapshot is not copied onto a live object.".into());
    }
    schema_ids_ok(applied, true)?;
    schema_ids_ok(binary, false)?;
    Ok(UpgradeCheck {
        pending: plan_upgrade(applied, binary)?,
        applies: false,
        restores_cryptographic_state: false,
    })
}

pub fn restore_conversation(snapshot: &str) -> Result<(), String> {
    let _ = snapshot;
    Err("A Marmot conversation is not portable. Recovery is a new onboarding, not a restored snapshot.".into())
}

pub fn restore_cryptographic_snapshot(snapshot: &str) -> Result<(), String> {
    let _ = snapshot;
    Err("A stale cryptographic snapshot is not copied onto a live object.".into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupManifest {
    pub includes: &'static [&'static str],
    pub excludes: &'static [&'static str],
}

pub fn backup_manifest() -> BackupManifest {
    BackupManifest {
        includes: &["catalog document", "check history counts"],
        excludes: EXCLUDED_FROM_BACKUP,
    }
}

const EXCLUDED_FROM_BACKUP: &[&str] = &[
    "nsec",
    "probe tokens",
    "Marmot conversation",
    "MLS state",
    "cryptographic snapshot",
];

/// Catalog document, history count, and schema ids. A conversation and a
/// cryptographic snapshot are not fields of this value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationalBackup {
    pub catalog: String,
    pub check_history_count: u64,
    pub schema: Vec<String>,
    pub excluded: &'static [&'static str],
}

pub struct BackupParts<'a> {
    pub catalog: &'a str,
    pub check_history_count: u64,
    pub schema: &'a [&'a str],
    pub conversation: Option<&'a str>,
    pub cryptographic_snapshot: Option<&'a str>,
}

/// Copies the operational fields and drops a conversation or snapshot the
/// caller still holds. This does not write a database.
pub fn prepare_backup(
    plan: &ProvisionPlan,
    parts: BackupParts<'_>,
) -> Result<OperationalBackup, String> {
    if smuggled(parts.catalog, parts.conversation) {
        return Err("backup refuses a conversation".into());
    }
    if smuggled(parts.catalog, parts.cryptographic_snapshot) {
        return Err("backup refuses a cryptographic snapshot".into());
    }
    if contains_credential(parts.catalog) {
        return Err("backup refuses key material".into());
    }
    validate_customer_catalog(plan, parts.catalog)?;
    schema_ids_ok(parts.schema, false)?;
    history_within_cap(parts.check_history_count)?;
    Ok(OperationalBackup {
        catalog: parts.catalog.to_string(),
        check_history_count: parts.check_history_count,
        schema: parts.schema.iter().map(|id| (*id).to_string()).collect(),
        excluded: EXCLUDED_FROM_BACKUP,
    })
}

pub fn backup_document(backup: &OperationalBackup) -> String {
    serde_json::json!({
        "version": 1,
        "catalog": backup.catalog,
        "checkHistoryCount": backup.check_history_count,
        "schema": backup.schema,
        "excluded": backup.excluded,
    })
    .to_string()
}

/// Catalog and history count from a backup document. A document that still
/// carries a conversation, MLS state, or a cryptographic snapshot is refused
/// whole. Nothing is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoredOperations {
    pub catalog: String,
    pub check_history_count: u64,
    pub pending_migrations: Vec<String>,
    pub wrote_database: bool,
    pub restored_conversation: bool,
    pub restored_cryptographic_snapshot: bool,
}

pub fn restore_backup(
    plan: &ProvisionPlan,
    document: &str,
    binary_schema: &[&str],
) -> Result<RestoredOperations, String> {
    if contains_credential(document) {
        return Err("backup refuses key material".into());
    }
    let value: serde_json::Value =
        serde_json::from_str(document).map_err(|_| "backup is not JSON".to_string())?;
    let object = value
        .as_object()
        .ok_or_else(|| "backup is not JSON".to_string())?;
    for key in object.keys() {
        if let Some(kind) = forbidden_backup_key(key) {
            return Err(restore_refusal(kind));
        }
        if !BACKUP_KEYS.contains(&key.as_str()) {
            return Err("backup contains a field the restore does not accept".into());
        }
    }
    if object.get("version").and_then(serde_json::Value::as_u64) != Some(1) {
        return Err("backup version is not accepted".into());
    }
    let catalog = object
        .get("catalog")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "backup is not JSON".to_string())?;
    let catalog_value: serde_json::Value =
        serde_json::from_str(catalog).map_err(|_| "customer catalog is not JSON".to_string())?;
    reject_forbidden_keys(&catalog_value)?;
    validate_customer_catalog(plan, catalog)?;
    let check_history_count = object
        .get("checkHistoryCount")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "backup is not JSON".to_string())?;
    history_within_cap(check_history_count)?;
    let schema_values = object
        .get("schema")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "backup is not JSON".to_string())?;
    let mut schema = Vec::with_capacity(schema_values.len());
    for id in schema_values {
        let id = id
            .as_str()
            .ok_or_else(|| "schema_unsupported".to_string())?;
        schema.push(id);
    }
    if schema.is_empty() {
        return Err("schema_unsupported".into());
    }
    if let Some(excluded) = object.get("excluded") {
        let labels = excluded
            .as_array()
            .ok_or_else(|| "backup contains a field the restore does not accept".to_string())?;
        for label in labels {
            let label = label
                .as_str()
                .ok_or_else(|| "backup contains a field the restore does not accept".to_string())?;
            if !EXCLUDED_FROM_BACKUP.contains(&label) {
                return Err("backup contains a field the restore does not accept".into());
            }
        }
    }
    let upgrade = check_upgrade(&schema, binary_schema, false)?;
    Ok(RestoredOperations {
        catalog: catalog.to_string(),
        check_history_count,
        pending_migrations: upgrade.pending,
        wrote_database: false,
        restored_conversation: false,
        restored_cryptographic_snapshot: false,
    })
}

const BACKUP_KEYS: &[&str] = &[
    "version",
    "catalog",
    "checkHistoryCount",
    "schema",
    "excluded",
];

fn smuggled(catalog: &str, payload: Option<&str>) -> bool {
    payload.is_some_and(|body| body.len() >= 16 && catalog.contains(body))
}

fn schema_ids_ok(ids: &[&str], allow_empty: bool) -> Result<(), String> {
    if ids.is_empty() && !allow_empty {
        return Err("schema_unsupported".into());
    }
    let mut seen = Vec::with_capacity(ids.len());
    for id in ids {
        if !migration_id_ok(id) || seen.contains(id) {
            return Err("schema_unsupported".into());
        }
        seen.push(*id);
    }
    Ok(())
}

fn migration_id_ok(id: &str) -> bool {
    let Some((number, name)) = id.split_once('_') else {
        return false;
    };
    number.len() == 4
        && number.bytes().all(|byte| byte.is_ascii_digit())
        && (1..=64).contains(&name.len())
        && !name.starts_with('_')
        && !name.ends_with('_')
        && !name.contains("__")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn history_within_cap(count: u64) -> Result<(), String> {
    let max = local_cost(
        LIMITS.max_monitors as u64,
        LIMITS.min_interval_seconds as u64,
        1,
    )?
    .check_rows_at_retention;
    if count > max {
        Err("check history is outside the hosted retention cap".into())
    } else {
        Ok(())
    }
}

fn forbidden_backup_key(key: &str) -> Option<&'static str> {
    let folded: String = key
        .chars()
        .filter(|ch| *ch != '_' && *ch != '-')
        .flat_map(char::to_lowercase)
        .collect();
    match folded.as_str() {
        "conversation" | "marmotconversation" => Some("conversation"),
        "mls"
        | "mlsstate"
        | "cryptographicsnapshot"
        | "snapshot"
        | "nsec"
        | "probetoken"
        | "credentials"
        | "ciphertext" => Some("snapshot"),
        _ => None,
    }
}

fn restore_refusal(kind: &str) -> String {
    if kind == "conversation" {
        "A Marmot conversation is not portable. Recovery is a new onboarding, not a restored snapshot.".into()
    } else {
        "A stale cryptographic snapshot is not copied onto a live object.".into()
    }
}

fn reject_forbidden_keys(value: &serde_json::Value) -> Result<(), String> {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                if let Some(kind) = forbidden_backup_key(key) {
                    return Err(restore_refusal(kind));
                }
                reject_forbidden_keys(child)?;
            }
            Ok(())
        }
        serde_json::Value::Array(items) => {
            for item in items {
                reject_forbidden_keys(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffboardPlan {
    pub customer_id: String,
    pub export_catalog: String,
    pub delete: Vec<String>,
    pub retention_days: u32,
    pub executed: bool,
    /// True after a version 2 export for this customer has been accepted.
    pub export_retained: bool,
}

pub fn plan_offboard(plan: &ProvisionPlan, catalog: &str) -> Result<OffboardPlan, String> {
    validate_customer_catalog(plan, catalog)?;
    let export = sanitize_text(catalog, 16_384);
    if export.contains("nsec1") {
        return Err("offboarding export still contains key material".into());
    }
    Ok(OffboardPlan {
        customer_id: plan.customer_id.clone(),
        export_catalog: export,
        delete: vec![
            plan.worker_name.clone(),
            plan.d1_name.clone(),
            plan.marmot_namespace.clone(),
        ],
        retention_days: LIMITS.retention_days,
        executed: false,
        export_retained: false,
    })
}

/// The internal production installation. Customer plans may share its
/// Cloudflare account. They may not name these resources.
const PRODUCTION_WORKERS: &[&str] = &["watchdog", "nostr-watchdog", "nostr-watchdog-marmot"];
const PRODUCTION_DATABASE_NAMES: &[&str] = &["nostr-watchdog"];
pub(crate) const PRODUCTION_DATABASE_ID: &str = "fbb00d08-4cd1-40a3-a4c5-437a439c1a09";
pub(crate) const PRODUCTION_NAMESPACE_ID: &str = "b47d426a56c1400394b9006a7225c355";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ResourceKind {
    Worker,
    Database,
    Namespace,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CloudResource {
    pub kind: ResourceKind,
    pub name: String,
    pub id: String,
    pub present: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StackRecord {
    pub customer_id: String,
    pub resources: Vec<CloudResource>,
    #[serde(default)]
    pub schema: Vec<String>,
    pub applied: bool,
    /// Set from the provider that created or refreshed the stack. Empty for a memory ledger.
    #[serde(default)]
    pub account_id: String,
    /// True only after worker settings were read and matched this record.
    #[serde(default)]
    pub bindings_verified: bool,
    /// True only after an explicit activation. Provisioning does not turn monitoring on.
    #[serde(default)]
    pub monitoring: bool,
}

/// Lookup is read-only. Create and delete are the only mutations.
pub trait HostedAccount {
    fn lookup(&mut self, kind: ResourceKind, name: &str) -> Result<Option<CloudResource>, String>;
    fn create(&mut self, kind: ResourceKind, name: &str) -> Result<CloudResource, String>;
    fn delete(&mut self, resource: &CloudResource) -> Result<(), String>;

    /// The Cloudflare account this handle is bound to. A memory ledger has none.
    fn bound_account(&self) -> Option<&str> {
        None
    }

    /// Confirms the Worker is not scheduling or sending alerts.
    ///
    /// A missing Worker is inactive. The memory ledger has no live Worker, so
    /// the stack record's monitoring flag is the check for that account.
    fn monitoring_inactive(&mut self, _worker_name: &str) -> Result<(), String> {
        Ok(())
    }
}

/// An account that lives in the caller's ledger. It does not call Cloudflare.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct MemoryAccount {
    #[serde(default)]
    resources: Vec<CloudResource>,
    #[serde(default)]
    next: u64,
    #[serde(skip)]
    fail_create: Option<ResourceKind>,
    #[serde(skip)]
    pub creates: u32,
    #[serde(skip)]
    pub deletes: u32,
}

impl MemoryAccount {
    pub fn fail_next_create(&mut self, kind: ResourceKind) {
        self.fail_create = Some(kind);
    }

    pub fn resource_count(&self) -> usize {
        self.resources.len()
    }
}

impl HostedAccount for MemoryAccount {
    fn lookup(&mut self, kind: ResourceKind, name: &str) -> Result<Option<CloudResource>, String> {
        Ok(self
            .resources
            .iter()
            .find(|item| item.kind == kind && item.name == name)
            .cloned())
    }

    fn create(&mut self, kind: ResourceKind, name: &str) -> Result<CloudResource, String> {
        if self.fail_create == Some(kind) {
            self.fail_create = None;
            return Err(format!("create failed for {name}"));
        }
        if self.lookup(kind, name)?.is_some() {
            return Err("the resource already exists".into());
        }
        self.next = self.next.saturating_add(1);
        let id = format!("local-{}-{}", kind_label(kind), self.next);
        let resource = CloudResource {
            kind,
            name: name.to_string(),
            id,
            present: true,
        };
        fence_resource(&resource)?;
        self.resources.push(resource.clone());
        self.creates = self.creates.saturating_add(1);
        Ok(resource)
    }

    fn delete(&mut self, resource: &CloudResource) -> Result<(), String> {
        fence_resource(resource)?;
        let before = self.resources.len();
        self.resources
            .retain(|item| !(item.kind == resource.kind && item.id == resource.id));
        if self.resources.len() == before {
            return Err("the resource is not in this account".into());
        }
        self.deletes = self.deletes.saturating_add(1);
        Ok(())
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct HostedLedger {
    #[serde(default)]
    pub account: MemoryAccount,
    #[serde(default)]
    stacks: Vec<StackRecord>,
}

impl HostedLedger {
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        serde_json::from_str(text).map_err(|_| "hosted ledger is not JSON".to_string())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn execute(&mut self, plan: &ProvisionPlan) -> Result<StackRecord, String> {
        if self
            .stack(plan)
            .is_some_and(|record| !record.account_id.is_empty())
        {
            return Err("this stack is bound to a cloudflare account".into());
        }
        let record = execute_provision(plan, &mut self.account)?;
        self.remember(record.clone());
        Ok(record)
    }

    pub fn execute_with(
        &mut self,
        plan: &ProvisionPlan,
        account: &mut dyn HostedAccount,
    ) -> Result<StackRecord, String> {
        let record = execute_provision(plan, account)?;
        self.remember(record.clone());
        Ok(record)
    }

    pub fn status(&self, plan: &ProvisionPlan) -> Result<StackRecord, String> {
        let mut account = self.account.clone();
        status_provision(plan, &mut account)
    }

    pub fn stack(&self, plan: &ProvisionPlan) -> Option<&StackRecord> {
        self.stacks
            .iter()
            .find(|item| item.customer_id == plan.customer_id)
    }

    pub fn refresh_cloudflare(
        &mut self,
        plan: &ProvisionPlan,
        account: &mut dyn HostedAccount,
    ) -> Result<StackRecord, String> {
        let schema = self
            .stack(plan)
            .map(|record| record.schema.clone())
            .unwrap_or_default();
        let mut record = status_provision(plan, account)?;
        if record.schema.is_empty() {
            record.schema = schema;
        }
        self.remember(record.clone());
        Ok(record)
    }

    pub fn destroy(&mut self, plan: &ProvisionPlan, confirm: bool) -> Result<(), String> {
        let record = self
            .stacks
            .iter()
            .find(|item| item.customer_id == plan.customer_id)
            .cloned()
            .ok_or_else(|| "the stack is not in this ledger".to_string())?;
        destroy_provision(plan, &record, &mut self.account, confirm)?;
        self.stacks
            .retain(|item| item.customer_id != plan.customer_id);
        Ok(())
    }

    /// Accepts a paused version 2 export for this customer, then deletes the
    /// recorded stack. A rejected export leaves the stack in place.
    pub fn destroy_with_export(
        &mut self,
        plan: &ProvisionPlan,
        confirm: bool,
        export: &str,
        binary_schema: &[&str],
    ) -> Result<(), String> {
        accept_offboard_export(plan, export, binary_schema)?;
        self.destroy(plan, confirm)
    }

    /// Deletes through the account the caller supplies, then drops the stack
    /// only when that deletion verified the resources are gone.
    pub fn destroy_with(
        &mut self,
        plan: &ProvisionPlan,
        confirm: bool,
        account: &mut dyn HostedAccount,
    ) -> Result<(), String> {
        let record = self
            .stacks
            .iter()
            .find(|item| item.customer_id == plan.customer_id)
            .cloned()
            .ok_or_else(|| "the stack is not in this ledger".to_string())?;
        destroy_provision(plan, &record, account, confirm)?;
        if confirm {
            self.stacks
                .retain(|item| item.customer_id != plan.customer_id);
        }
        Ok(())
    }

    pub fn set_bindings_verified(
        &mut self,
        plan: &ProvisionPlan,
        verified: bool,
    ) -> Result<(), String> {
        let record = self
            .stacks
            .iter_mut()
            .find(|item| item.customer_id == plan.customer_id)
            .ok_or_else(|| "the stack is not in this ledger".to_string())?;
        if verified && !record.applied {
            return Err("worker bindings are not verified".into());
        }
        record.bindings_verified = verified;
        if !verified {
            record.monitoring = false;
        }
        Ok(())
    }

    pub fn bind_account(&mut self, plan: &ProvisionPlan, account_id: &str) -> Result<(), String> {
        if !account_id_ok(account_id) {
            return Err("account id is invalid".into());
        }
        let record = self
            .stacks
            .iter_mut()
            .find(|item| item.customer_id == plan.customer_id)
            .ok_or_else(|| "the stack is not in this ledger".to_string())?;
        record.account_id = account_id.to_string();
        Ok(())
    }

    pub fn set_monitoring(&mut self, plan: &ProvisionPlan, enabled: bool) -> Result<(), String> {
        let record = self
            .stacks
            .iter_mut()
            .find(|item| item.customer_id == plan.customer_id)
            .ok_or_else(|| "the stack is not in this ledger".to_string())?;
        if enabled && !record.bindings_verified {
            return Err("worker bindings are not verified".into());
        }
        record.monitoring = enabled;
        Ok(())
    }

    pub fn upgrade(
        &mut self,
        plan: &ProvisionPlan,
        binary: &[&str],
        restore_snapshot: bool,
    ) -> Result<UpgradeCheck, String> {
        let record = self
            .stacks
            .iter_mut()
            .find(|item| item.customer_id == plan.customer_id)
            .ok_or_else(|| "the stack is not in this ledger".to_string())?;
        execute_upgrade(plan, record, binary, restore_snapshot)
    }

    pub fn apply_schema(
        &mut self,
        plan: &ProvisionPlan,
        binary: &[(&str, &str)],
        target: &mut dyn SchemaTarget,
        restore_snapshot: bool,
    ) -> Result<UpgradeCheck, String> {
        let record = self
            .stacks
            .iter_mut()
            .find(|item| item.customer_id == plan.customer_id)
            .ok_or_else(|| "the stack is not in this ledger".to_string())?;
        apply_customer_schema(plan, record, binary, target, restore_snapshot)
    }

    fn remember(&mut self, record: StackRecord) {
        if let Some(existing) = self
            .stacks
            .iter_mut()
            .find(|item| item.customer_id == record.customer_id)
        {
            let schema = std::mem::take(&mut existing.schema);
            let account_id = existing.account_id.clone();
            *existing = record;
            if existing.schema.is_empty() {
                existing.schema = schema;
            }
            if existing.account_id.is_empty() {
                existing.account_id = account_id;
            }
        } else {
            self.stacks.push(record);
        }
    }
}

pub fn status_provision(
    plan: &ProvisionPlan,
    account: &mut dyn HostedAccount,
) -> Result<StackRecord, String> {
    reconcile(plan, account, false)
}

pub fn execute_provision(
    plan: &ProvisionPlan,
    account: &mut dyn HostedAccount,
) -> Result<StackRecord, String> {
    reconcile(plan, account, true)
}

fn reconcile(
    plan: &ProvisionPlan,
    account: &mut dyn HostedAccount,
    apply: bool,
) -> Result<StackRecord, String> {
    fence_plan(plan)?;
    if let Some(bound) = account.bound_account() {
        if !account_id_ok(bound) {
            return Err("account id is invalid".into());
        }
    }
    // The database is first. A provider that cannot create the Worker or the
    // namespace in this step leaves those slots empty so the database id can
    // be saved and a later deploy can resume.
    let wanted = [
        (ResourceKind::Database, plan.d1_name.clone()),
        (ResourceKind::Worker, plan.worker_name.clone()),
        (ResourceKind::Namespace, plan.marmot_namespace.clone()),
    ];
    let mut resources = Vec::with_capacity(wanted.len());
    for (kind, name) in wanted {
        if let Some(found) = account.lookup(kind, &name)? {
            if found.kind != kind || found.name != name || !found.present || found.id.is_empty() {
                return Err("the account returned a resource this plan does not own".into());
            }
            fence_resource(&found)?;
            resources.push(found);
            continue;
        }
        if !apply {
            resources.push(absent_resource(kind, name));
            continue;
        }
        match account.create(kind, &name) {
            Ok(created) => {
                if created.kind != kind
                    || created.name != name
                    || !created.present
                    || created.id.is_empty()
                {
                    return Err("the account created a resource this plan does not own".into());
                }
                fence_resource(&created)?;
                resources.push(created);
            }
            Err(error) if kind != ResourceKind::Database && provision_deferred(&error) => {
                resources.push(absent_resource(kind, name));
            }
            Err(error) => return Err(error),
        }
    }
    let applied = resources.iter().all(|item| item.present);
    Ok(StackRecord {
        customer_id: plan.customer_id.clone(),
        resources,
        schema: Vec::new(),
        applied,
        account_id: account.bound_account().unwrap_or("").to_string(),
        bindings_verified: false,
        monitoring: false,
    })
}

fn absent_resource(kind: ResourceKind, name: String) -> CloudResource {
    CloudResource {
        kind,
        name,
        id: String::new(),
        present: false,
    }
}

fn provision_deferred(error: &str) -> bool {
    error.contains("watchdog-hosted deploy")
        || error.contains("namespace metadata is recorded after")
}

pub fn destroy_provision(
    plan: &ProvisionPlan,
    record: &StackRecord,
    account: &mut dyn HostedAccount,
    confirm: bool,
) -> Result<(), String> {
    fence_plan(plan)?;
    if record.customer_id != plan.customer_id {
        return Err("the stack belongs to a different customer".into());
    }
    match (record.account_id.as_str(), account.bound_account()) {
        ("", None) => {}
        ("", Some(_)) => {
            return Err("this stack is not bound to that cloudflare account".into());
        }
        (_, None) => {
            return Err(
                "this stack is bound to a cloudflare account; the memory ledger cannot delete it"
                    .into(),
            );
        }
        (recorded, Some(bound)) if recorded == bound => {}
        _ => return Err("the stack belongs to a different cloudflare account".into()),
    }
    if account.bound_account().is_some() {
        account.monitoring_inactive(&plan.worker_name)?;
    } else if record.monitoring {
        return Err("monitoring is still active".into());
    }
    if !confirm {
        return Err("dry run does not delete Cloudflare resources".into());
    }
    let owned = deletion_targets(plan, record)?;
    let mut present = Vec::new();
    for resource in &owned {
        if !resource.present {
            match account.lookup(resource.kind, &resource.name)? {
                None => continue,
                Some(_) => {
                    return Err("the account has a resource this stack did not record".into());
                }
            }
        }
        fence_resource(resource)?;
        match account.lookup(resource.kind, &resource.name)? {
            Some(current) if current.id == resource.id && current.present => {
                fence_resource(&current)?;
                present.push(current);
            }
            Some(_) => return Err("the account id does not match the stack record".into()),
            None => {}
        }
    }
    for resource in &present {
        if let Err(error) = account.delete(resource) {
            if resource.kind == ResourceKind::Namespace && namespace_follows_worker(&error) {
                continue;
            }
            return Err(error);
        }
    }
    for resource in &owned {
        if account.lookup(resource.kind, &resource.name)?.is_some() {
            return Err("a recorded resource is still present".into());
        }
    }
    Ok(())
}

fn namespace_follows_worker(error: &str) -> bool {
    error.contains("delete the customer Worker")
}

pub fn execute_offboard(
    plan: &OffboardPlan,
    record: &StackRecord,
    account: &mut dyn HostedAccount,
    confirm: bool,
    export: &str,
    binary_schema: &[&str],
) -> Result<OffboardPlan, String> {
    if plan.executed {
        return Err("offboarding already ran".into());
    }
    if plan.export_catalog.contains("nsec1") {
        return Err("offboarding export still contains key material".into());
    }
    let provision = plan_from_offboard(plan)?;
    accept_offboard_export(&provision, export, binary_schema)?;
    destroy_provision(&provision, record, account, confirm)?;
    let mut done = plan.clone();
    done.executed = true;
    done.export_retained = true;
    Ok(done)
}

/// The export is a version 2 backup for this customer, with monitoring paused.
/// Production ids in the document are refused. This does not delete anything.
pub fn accept_offboard_export(
    plan: &ProvisionPlan,
    export: &str,
    binary_schema: &[&str],
) -> Result<(), String> {
    fence_plan(plan)?;
    let opened = crate::operational_backup::open_operational_backup(
        export,
        &plan.customer_id,
        binary_schema,
    )?;
    if !opened.monitoring_paused {
        return Err("offboarding export would activate monitoring".into());
    }
    Ok(())
}

pub fn execute_upgrade(
    plan: &ProvisionPlan,
    record: &mut StackRecord,
    binary: &[&str],
    restore_snapshot: bool,
) -> Result<UpgradeCheck, String> {
    fence_plan(plan)?;
    if record.customer_id != plan.customer_id {
        return Err("the stack belongs to a different customer".into());
    }
    if !record.applied {
        return Err("the stack is not applied".into());
    }
    for resource in &record.resources {
        fence_resource(resource)?;
    }
    let applied: Vec<&str> = record.schema.iter().map(String::as_str).collect();
    let mut check = check_upgrade(&applied, binary, restore_snapshot)?;
    if check.pending.is_empty() {
        return Ok(check);
    }
    record.schema.extend(check.pending.iter().cloned());
    check.applies = true;
    check.restores_cryptographic_state = false;
    Ok(check)
}

/// Reads the ids already committed and applies one migration statement.
///
/// `applied_ids` is the database ledger, not the stack record. `apply_migration`
/// commits that id only when its SQL succeeds.
pub trait SchemaTarget {
    fn applied_ids(&mut self) -> Result<Vec<String>, String>;
    fn apply_migration(&mut self, id: &str, sql: &str) -> Result<(), String>;
}

/// Applies each pending migration on the customer database, then records that
/// id. A failed statement leaves later ids off the stack record. A snapshot is
/// not restored. `applies` is true only after SQL ran.
pub fn apply_customer_schema(
    plan: &ProvisionPlan,
    record: &mut StackRecord,
    binary: &[(&str, &str)],
    target: &mut dyn SchemaTarget,
    restore_snapshot: bool,
) -> Result<UpgradeCheck, String> {
    fence_plan(plan)?;
    if record.customer_id != plan.customer_id {
        return Err("the stack belongs to a different customer".into());
    }
    if !record.applied {
        return Err("the stack is not applied".into());
    }
    for resource in &record.resources {
        fence_resource(resource)?;
    }
    if restore_snapshot {
        return Err("A stale cryptographic snapshot is not copied onto a live object.".into());
    }
    let ids: Vec<&str> = binary.iter().map(|(id, _)| *id).collect();
    let applied_owned = target.applied_ids()?;
    let applied_refs: Vec<&str> = applied_owned.iter().map(String::as_str).collect();
    let mut check = check_upgrade(&applied_refs, &ids, restore_snapshot)?;
    if check.pending.is_empty() {
        record.schema = applied_owned;
        return Ok(check);
    }
    let pending = check.pending.clone();
    let mut statements = Vec::with_capacity(pending.len());
    for id in &pending {
        let sql = binary
            .iter()
            .find(|(name, _)| name == id)
            .map(|(_, sql)| *sql)
            .filter(|sql| !sql.trim().is_empty())
            .ok_or_else(|| "schema_unsupported".to_string())?;
        statements.push((id.clone(), sql));
    }
    record.schema = applied_owned;
    for (id, sql) in &statements {
        target.apply_migration(id, sql)?;
        record.schema.push(id.clone());
    }
    check.applies = true;
    check.restores_cryptographic_state = false;
    Ok(check)
}

pub trait RestoreTarget {
    fn replace_catalog(&mut self, catalog: &str) -> Result<(), String>;
    fn apply_pending(&mut self, pending: &[String]) -> Result<(), String>;
}

/// The stack belongs to this customer, is already applied, and does not name
/// the production Worker, D1 database, or Marmot namespace.
pub fn require_applied_customer(plan: &ProvisionPlan, record: &StackRecord) -> Result<(), String> {
    fence_plan(plan)?;
    if record.customer_id != plan.customer_id || !record.applied {
        return Err("restore requires the customer's applied stack".into());
    }
    for resource in &record.resources {
        fence_resource(resource)?;
    }
    Ok(())
}

pub fn restore_isolated(
    plan: &ProvisionPlan,
    record: &StackRecord,
    document: &str,
    binary_schema: &[&str],
    target: &mut dyn RestoreTarget,
) -> Result<RestoredOperations, String> {
    fence_plan(plan)?;
    if record.customer_id != plan.customer_id || !record.applied {
        return Err("restore requires the customer's applied stack".into());
    }
    for resource in &record.resources {
        fence_resource(resource)?;
    }
    let mut restored = restore_backup(plan, document, binary_schema)?;
    target.replace_catalog(&restored.catalog)?;
    target.apply_pending(&restored.pending_migrations)?;
    restored.wrote_database = true;
    restored.restored_conversation = false;
    restored.restored_cryptographic_snapshot = false;
    Ok(restored)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountCall {
    pub method: &'static str,
    pub path: String,
    pub body: Option<String>,
}

pub fn cloudflare_d1_create(account_id: &str, database_name: &str) -> Result<AccountCall, String> {
    if !account_id_ok(account_id) || production_database_name(database_name) {
        return Err(production_refusal());
    }
    guard_call(AccountCall {
        method: "POST",
        path: format!("/accounts/{account_id}/d1/database"),
        body: Some(serde_json::json!({ "name": database_name }).to_string()),
    })
}

pub fn cloudflare_d1_list(account_id: &str) -> Result<AccountCall, String> {
    if !account_id_ok(account_id) {
        return Err("account id is invalid".into());
    }
    guard_call(AccountCall {
        method: "GET",
        path: format!("/accounts/{account_id}/d1/database"),
        body: None,
    })
}

pub fn cloudflare_d1_delete(account_id: &str, database_id: &str) -> Result<AccountCall, String> {
    if !account_id_ok(account_id)
        || !database_id_ok(database_id)
        || production_database_id(database_id)
    {
        return Err(production_refusal());
    }
    guard_call(AccountCall {
        method: "DELETE",
        path: format!("/accounts/{account_id}/d1/database/{database_id}"),
        body: None,
    })
}

pub fn cloudflare_workers_get(account_id: &str, script_name: &str) -> Result<AccountCall, String> {
    if !account_id_ok(account_id) || production_worker(script_name) {
        return Err(production_refusal());
    }
    guard_call(AccountCall {
        method: "GET",
        path: format!("/accounts/{account_id}/workers/scripts/{script_name}"),
        body: None,
    })
}

pub fn cloudflare_workers_delete(
    account_id: &str,
    script_name: &str,
) -> Result<AccountCall, String> {
    if !account_id_ok(account_id) || production_worker(script_name) {
        return Err(production_refusal());
    }
    guard_call(AccountCall {
        method: "DELETE",
        path: format!("/accounts/{account_id}/workers/scripts/{script_name}"),
        body: None,
    })
}

pub fn cloudflare_workers_settings(
    account_id: &str,
    script_name: &str,
) -> Result<AccountCall, String> {
    if !account_id_ok(account_id) || production_worker(script_name) {
        return Err(production_refusal());
    }
    guard_call(AccountCall {
        method: "GET",
        path: format!("/accounts/{account_id}/workers/scripts/{script_name}/settings"),
        body: None,
    })
}

/// Invokes a guarded Cloudflare account API call under `/accounts/{account_id}`.
pub trait CloudflareInvoker {
    fn invoke(&mut self, account_id: &str, call: &AccountCall)
        -> Result<serde_json::Value, String>;
}

/// A live Cloudflare account used for dedicated stacks. Database rows use the
/// account API. A Worker must already exist, or be created by a later deploy
/// step, before namespace metadata can be read from its bindings.
pub struct CloudflareAccount<'a, I: CloudflareInvoker + ?Sized> {
    account_id: &'a str,
    invoker: &'a mut I,
}

impl<'a, I: CloudflareInvoker + ?Sized> CloudflareAccount<'a, I> {
    pub fn new(account_id: &'a str, invoker: &'a mut I) -> Self {
        Self {
            account_id,
            invoker,
        }
    }

    /// Reads the Worker settings and requires this customer's database, Marmot
    /// namespace, and hosted isolation flag.
    pub fn verify_bindings(
        &mut self,
        plan: &ProvisionPlan,
        record: &StackRecord,
    ) -> Result<(), String> {
        if record.customer_id != plan.customer_id {
            return Err("the stack belongs to a different customer".into());
        }
        if record.account_id != self.account_id {
            return Err("the stack belongs to a different cloudflare account".into());
        }
        let database_id = database_id_for_stack(record, plan)?;
        let namespace_id = record
            .resources
            .iter()
            .find(|item| item.kind == ResourceKind::Namespace && item.present)
            .map(|item| item.id.as_str());
        let call = cloudflare_workers_settings(self.account_id, &plan.worker_name)?;
        let body = self.invoker.invoke(self.account_id, &call)?;
        if api_missing(&body) {
            return Err("worker bindings are not verified".into());
        }
        api_ok(&body)?;
        verify_hosted_bindings(plan, &database_id, namespace_id, &body)
    }
}

impl<I: CloudflareInvoker + ?Sized> HostedAccount for CloudflareAccount<'_, I> {
    fn bound_account(&self) -> Option<&str> {
        Some(self.account_id)
    }

    fn monitoring_inactive(&mut self, worker_name: &str) -> Result<(), String> {
        let call = cloudflare_workers_settings(self.account_id, worker_name)?;
        let body = self.invoker.invoke(self.account_id, &call)?;
        if api_missing(&body) {
            return Ok(());
        }
        api_ok(&body)?;
        worker_is_inactive(&body)
    }

    fn lookup(&mut self, kind: ResourceKind, name: &str) -> Result<Option<CloudResource>, String> {
        match kind {
            ResourceKind::Database => lookup_d1(self.account_id, self.invoker, name),
            ResourceKind::Worker => lookup_worker(self.account_id, self.invoker, name),
            ResourceKind::Namespace => lookup_namespace(self.account_id, self.invoker, name),
        }
    }

    fn create(&mut self, kind: ResourceKind, name: &str) -> Result<CloudResource, String> {
        fence_resource(&CloudResource {
            kind,
            name: name.to_string(),
            id: String::new(),
            present: false,
        })?;
        match kind {
            ResourceKind::Database => create_d1(self.account_id, self.invoker, name),
            ResourceKind::Worker => Err(
                "worker creation requires `watchdog-hosted deploy` after D1 provisioning".into(),
            ),
            ResourceKind::Namespace => {
                Err("namespace metadata is recorded after the customer Worker is deployed".into())
            }
        }
    }

    fn delete(&mut self, resource: &CloudResource) -> Result<(), String> {
        fence_resource(resource)?;
        match resource.kind {
            ResourceKind::Database => {
                let call = cloudflare_d1_delete(self.account_id, &resource.id)?;
                let body = self.invoker.invoke(self.account_id, &call)?;
                api_ok(&body)?;
                Ok(())
            }
            ResourceKind::Worker => {
                let call = cloudflare_workers_delete(self.account_id, &resource.name)?;
                let body = self.invoker.invoke(self.account_id, &call)?;
                if api_missing(&body) {
                    return Ok(());
                }
                api_ok(&body)?;
                Ok(())
            }
            ResourceKind::Namespace => {
                Err("delete the customer Worker; the namespace is removed with that script".into())
            }
        }
    }
}

fn api_ok(body: &serde_json::Value) -> Result<(), String> {
    if body.get("success").and_then(serde_json::Value::as_bool) == Some(true) {
        Ok(())
    } else {
        Err("cloudflare api call failed".into())
    }
}

fn api_missing(body: &serde_json::Value) -> bool {
    body.get("success").and_then(serde_json::Value::as_bool) == Some(false)
        && body
            .get("errors")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|errors| {
                errors.iter().any(|error| {
                    error.get("code").and_then(serde_json::Value::as_u64) == Some(10_007)
                })
            })
}

fn lookup_d1<I: CloudflareInvoker + ?Sized>(
    account_id: &str,
    invoker: &mut I,
    name: &str,
) -> Result<Option<CloudResource>, String> {
    if production_database_name(name) {
        return Err(production_refusal());
    }
    let call = cloudflare_d1_list(account_id)?;
    let body = invoker.invoke(account_id, &call)?;
    api_ok(&body)?;
    let Some(rows) = body.get("result").and_then(serde_json::Value::as_array) else {
        return Ok(None);
    };
    for row in rows {
        if row.get("name").and_then(serde_json::Value::as_str) != Some(name) {
            continue;
        }
        let Some(id) = row.get("uuid").and_then(serde_json::Value::as_str) else {
            continue;
        };
        return Ok(Some(CloudResource {
            kind: ResourceKind::Database,
            name: name.to_string(),
            id: id.to_string(),
            present: true,
        }));
    }
    Ok(None)
}

fn create_d1<I: CloudflareInvoker + ?Sized>(
    account_id: &str,
    invoker: &mut I,
    name: &str,
) -> Result<CloudResource, String> {
    let call = cloudflare_d1_create(account_id, name)?;
    let body = invoker.invoke(account_id, &call)?;
    api_ok(&body)?;
    let result = body
        .get("result")
        .ok_or_else(|| "d1 create returned no result".to_string())?;
    let id = result
        .get("uuid")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "d1 create returned no uuid".to_string())?;
    Ok(CloudResource {
        kind: ResourceKind::Database,
        name: name.to_string(),
        id: id.to_string(),
        present: true,
    })
}

fn lookup_worker<I: CloudflareInvoker + ?Sized>(
    account_id: &str,
    invoker: &mut I,
    name: &str,
) -> Result<Option<CloudResource>, String> {
    let call = cloudflare_workers_get(account_id, name)?;
    let body = invoker.invoke(account_id, &call)?;
    if api_missing(&body) {
        return Ok(None);
    }
    api_ok(&body)?;
    Ok(Some(CloudResource {
        kind: ResourceKind::Worker,
        name: name.to_string(),
        id: name.to_string(),
        present: true,
    }))
}

fn lookup_namespace<I: CloudflareInvoker + ?Sized>(
    account_id: &str,
    invoker: &mut I,
    namespace_name: &str,
) -> Result<Option<CloudResource>, String> {
    let worker_name = worker_name_for_namespace(namespace_name)?;
    let call = cloudflare_workers_settings(account_id, &worker_name)?;
    let body = invoker.invoke(account_id, &call)?;
    if api_missing(&body) {
        return Ok(None);
    }
    api_ok(&body)?;
    let bindings = body
        .get("result")
        .and_then(|row| row.get("bindings"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "worker settings returned no bindings".to_string())?;
    for binding in bindings {
        if binding.get("type").and_then(serde_json::Value::as_str)
            != Some("durable_object_namespace")
        {
            continue;
        }
        if binding.get("name").and_then(serde_json::Value::as_str) != Some("MARMOT_SENDER") {
            continue;
        }
        let Some(id) = binding
            .get("namespace_id")
            .or_else(|| binding.get("namespaceId"))
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        if production_namespace_id(id) {
            return Err(production_refusal());
        }
        return Ok(Some(CloudResource {
            kind: ResourceKind::Namespace,
            name: namespace_name.to_string(),
            id: id.to_string(),
            present: true,
        }));
    }
    Ok(None)
}

fn worker_name_for_namespace(namespace_name: &str) -> Result<String, String> {
    let worker = namespace_name
        .strip_suffix("-marmot")
        .ok_or_else(|| "namespace name does not match a watchdog worker".to_string())?;
    if !worker.starts_with("watchdog-") {
        return Err("namespace name does not match a watchdog worker".into());
    }
    Ok(worker.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WranglerCommand {
    pub args: Vec<String>,
}

/// The D1 create Wrangler would run for this plan. The production config is
/// not an argument. Nothing is spawned here.
pub fn wrangler_d1_create(plan: &ProvisionPlan) -> Result<WranglerCommand, String> {
    fence_plan(plan)?;
    let command = WranglerCommand {
        args: vec![
            "d1".to_string(),
            "create".to_string(),
            plan.d1_name.clone(),
            "--update-config=false".to_string(),
        ],
    };
    if command.args.iter().any(|arg| production_marker(arg)) {
        return Err(production_refusal());
    }
    Ok(command)
}

/// Wrangler command that applies this binary's migration files to the customer
/// D1 named in the config. The production database name and id are refused
/// before any process is started.
pub fn wrangler_d1_migrations_apply(
    plan: &ProvisionPlan,
    config_path: &str,
    config_text: &str,
) -> Result<WranglerCommand, String> {
    fence_plan(plan)?;
    if config_path.ends_with("wrangler.production.toml")
        || production_marker(config_path)
        || production_marker(config_text)
    {
        return Err(production_refusal());
    }
    let database_id = database_id_in_config(config_text)?;
    require_hosted_config(config_text, plan, &database_id)?;
    let command = WranglerCommand {
        args: vec![
            "d1".to_string(),
            "migrations".to_string(),
            "apply".to_string(),
            plan.d1_name.clone(),
            "--config".to_string(),
            config_path.to_string(),
            "--remote".to_string(),
        ],
    };
    if command.args.iter().any(|arg| production_marker(arg)) {
        return Err(production_refusal());
    }
    Ok(command)
}

/// Wrangler command that exports the remote customer D1 named in the config to
/// a SQL file. The production database is refused before any process is started.
pub fn wrangler_d1_export(
    plan: &ProvisionPlan,
    config_path: &str,
    config_text: &str,
    output_path: &str,
) -> Result<WranglerCommand, String> {
    fence_plan(plan)?;
    if config_path.ends_with("wrangler.production.toml")
        || production_marker(config_path)
        || production_marker(config_text)
        || production_marker(output_path)
    {
        return Err(production_refusal());
    }
    let database_id = database_id_in_config(config_text)?;
    require_hosted_config(config_text, plan, &database_id)?;
    if output_path.is_empty() {
        return Err("export output path is required".into());
    }
    let command = WranglerCommand {
        args: vec![
            "d1".to_string(),
            "export".to_string(),
            plan.d1_name.clone(),
            "--config".to_string(),
            config_path.to_string(),
            "--remote".to_string(),
            "--output".to_string(),
            output_path.to_string(),
            "--skip-confirmation".to_string(),
        ],
    };
    if command.args.iter().any(|arg| production_marker(arg)) {
        return Err(production_refusal());
    }
    Ok(command)
}

/// Wrangler command that runs a SQL file against the remote customer D1 named
/// in the config. The production database is refused before any process starts.
pub fn wrangler_d1_execute_file(
    plan: &ProvisionPlan,
    config_path: &str,
    config_text: &str,
    file_path: &str,
) -> Result<WranglerCommand, String> {
    fence_plan(plan)?;
    if config_path.ends_with("wrangler.production.toml")
        || production_marker(config_path)
        || production_marker(config_text)
        || production_marker(file_path)
    {
        return Err(production_refusal());
    }
    let database_id = database_id_in_config(config_text)?;
    require_hosted_config(config_text, plan, &database_id)?;
    if file_path.is_empty() {
        return Err("execute file path is required".into());
    }
    let command = WranglerCommand {
        args: vec![
            "d1".to_string(),
            "execute".to_string(),
            plan.d1_name.clone(),
            "--config".to_string(),
            config_path.to_string(),
            "--remote".to_string(),
            "--file".to_string(),
            file_path.to_string(),
        ],
    };
    if command.args.iter().any(|arg| production_marker(arg)) {
        return Err(production_refusal());
    }
    Ok(command)
}

pub fn database_id_for_stack(record: &StackRecord, plan: &ProvisionPlan) -> Result<String, String> {
    record
        .resources
        .iter()
        .find(|item| item.kind == ResourceKind::Database && item.name == plan.d1_name)
        .filter(|item| item.present && !item.id.is_empty())
        .map(|item| item.id.clone())
        .ok_or_else(|| "the ledger has no database id for this stack".to_string())
}

pub fn wrangler_deploy(config_path: &str) -> Result<WranglerCommand, String> {
    if production_marker(config_path) {
        return Err(production_refusal());
    }
    Ok(WranglerCommand {
        args: vec![
            "deploy".to_string(),
            "--config".to_string(),
            config_path.to_string(),
        ],
    })
}

pub fn run_wrangler(
    command: &WranglerCommand,
    execute: bool,
    run: &mut dyn FnMut(&[String]) -> Result<(), String>,
) -> Result<(), String> {
    if command.args.iter().any(|arg| production_marker(arg)) {
        return Err(production_refusal());
    }
    if !execute {
        return Ok(());
    }
    run(&command.args)
}

/// A customer Wrangler file.
///
/// Monitoring stays off unless `monitoring` is set. The file does not copy the
/// internal installation's routes, transfers, targets, or secret values.
/// Group conversations are not enabled; direct conversations stay the default.
pub fn customer_wrangler_toml(
    plan: &ProvisionPlan,
    account_id: &str,
    database_id: &str,
    monitoring: bool,
) -> Result<String, String> {
    fence_plan(plan)?;
    if !account_id_ok(account_id) {
        return Err("account id is invalid".into());
    }
    if production_database_id(database_id) {
        return Err(production_refusal());
    }
    if !database_id_ok(database_id) {
        return Err("database id is invalid".into());
    }
    let enabled = if monitoring { "true" } else { "false" };
    let toml = format!(
        "\
name = \"{worker}\"
account_id = \"{account_id}\"
main = \"crates/watchdog-worker/production.mjs\"
compatibility_date = \"2026-11-22\"
compatibility_flags = [\"nodejs_compat\", \"disallow_importable_env\"]
workers_dev = true
preview_urls = false

[build]
command = \"sh scripts/build-production-workers.sh\"

[limits]
cpu_ms = 30000

[observability]
enabled = true

[observability.logs]
enabled = true
head_sampling_rate = 1

[observability.traces]
enabled = true
head_sampling_rate = 1

[triggers]
crons = [\"* * * * *\", \"0 * * * *\"]

[vars]
ENVIRONMENT = \"hosted\"
WATCHDOG_ENABLED = \"{enabled}\"
ALERTS_ENABLED = \"false\"
ENABLE_NIP17 = \"false\"
ENABLE_MARMOT = \"false\"
HOSTED_INSTANCE = \"true\"
WATCHDOG_OPERATOR_TRUST = \"hosted\"
CHECK_CONCURRENCY = \"2\"
PRIVATE_NETWORK_PROFILE = \"false\"
MARMOT_ALLOW_LOOPBACK = \"0\"
MARMOT_BOOTSTRAP_RELAYS = \"wss://nos.lol,wss://relay.primal.net\"

[secrets]
required = [\"OPERATOR_TOKEN\", \"MARMOT_OPERATOR_TOKEN\", \"MARMOT_STORAGE_KEY\"]

[[d1_databases]]
binding = \"DB\"
database_name = \"{database}\"
database_id = \"{database_id}\"
migrations_dir = \"migrations\"

[[durable_objects.bindings]]
name = \"MARMOT_SENDER\"
class_name = \"MarmotSender\"

[[migrations]]
tag = \"marmot-v1\"
new_sqlite_classes = [\"MarmotSender\"]
",
        worker = plan.worker_name,
        database = plan.d1_name,
    );
    require_hosted_config(&toml, plan, database_id)?;
    if monitoring {
        if !toml.contains("WATCHDOG_ENABLED = \"true\"") {
            return Err("hosted config would not activate monitoring".into());
        }
    } else if !toml.contains("WATCHDOG_ENABLED = \"false\"") {
        return Err("hosted deploy would activate monitoring".into());
    }
    Ok(toml)
}

/// The file is a hosted customer Worker for this plan and database.
///
/// Missing isolation, a production resource, a transferred class, or a group
/// conversation mode is refused. This does not deploy anything.
pub fn require_hosted_config(
    config: &str,
    plan: &ProvisionPlan,
    database_id: &str,
) -> Result<(), String> {
    fence_plan(plan)?;
    if production_marker(config) || config.contains("transferred_classes") {
        return Err(production_refusal());
    }
    if config.contains("CONVERSATION_MODE") || config.contains("GROUP_NAME") {
        return Err("hosted config must not enable a group conversation".into());
    }
    if config.contains("custom_domain") {
        return Err("hosted config must not copy a production route".into());
    }
    let required = [
        format!("name = \"{}\"", plan.worker_name),
        format!("database_name = \"{}\"", plan.d1_name),
        format!("database_id = \"{database_id}\""),
        "HOSTED_INSTANCE = \"true\"".to_string(),
        "WATCHDOG_OPERATOR_TRUST = \"hosted\"".to_string(),
        "PRIVATE_NETWORK_PROFILE = \"false\"".to_string(),
        "CHECK_CONCURRENCY = \"2\"".to_string(),
        "binding = \"DB\"".to_string(),
        "name = \"MARMOT_SENDER\"".to_string(),
        "class_name = \"MarmotSender\"".to_string(),
        "new_sqlite_classes = [\"MarmotSender\"]".to_string(),
        "compatibility_date = \"2026-11-22\"".to_string(),
        "nodejs_compat".to_string(),
        "main = \"crates/watchdog-worker/production.mjs\"".to_string(),
        "migrations_dir = \"migrations\"".to_string(),
    ];
    if required.iter().any(|needle| !config.contains(needle)) {
        return Err("hosted worker config is incomplete".into());
    }
    if config.contains("HOSTED_INSTANCE = \"false\"")
        || config.contains("WATCHDOG_OPERATOR_TRUST = \"trusted\"")
    {
        return Err("hosted worker config is incomplete".into());
    }
    Ok(())
}

/// Worker settings from the account API match this customer's database,
/// Marmot namespace, and hosted isolation flag.
pub fn verify_hosted_bindings(
    plan: &ProvisionPlan,
    database_id: &str,
    namespace_id: Option<&str>,
    settings: &serde_json::Value,
) -> Result<(), String> {
    fence_plan(plan)?;
    if production_database_id(database_id) || !database_id_ok(database_id) {
        return Err(production_refusal());
    }
    if namespace_id.is_some_and(production_namespace_id) {
        return Err(production_refusal());
    }
    let bindings = settings
        .get("result")
        .and_then(|row| row.get("bindings"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "worker bindings are not verified".to_string())?;
    let mut saw_database = false;
    let mut saw_hosted = false;
    let mut saw_namespace = false;
    for binding in bindings {
        let kind = binding.get("type").and_then(serde_json::Value::as_str);
        let name = binding.get("name").and_then(serde_json::Value::as_str);
        if kind == Some("d1") && name == Some("DB") {
            let id = binding
                .get("id")
                .or_else(|| binding.get("database_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if production_database_id(id) || id != database_id {
                return Err("worker binding does not match this customer's database".into());
            }
            saw_database = true;
        }
        if kind == Some("plain_text") && name == Some("HOSTED_INSTANCE") {
            if binding.get("text").and_then(serde_json::Value::as_str) != Some("true") {
                return Err("hosted isolation is not enabled on the worker".into());
            }
            saw_hosted = true;
        }
        if kind == Some("durable_object_namespace") && name == Some("MARMOT_SENDER") {
            let id = binding
                .get("namespace_id")
                .or_else(|| binding.get("namespaceId"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if production_namespace_id(id) || id.is_empty() {
                return Err(production_refusal());
            }
            let class = binding
                .get("class_name")
                .or_else(|| binding.get("className"))
                .and_then(serde_json::Value::as_str);
            if class != Some("MarmotSender") {
                return Err("marmot binding is not the dedicated sender class".into());
            }
            if let Some(expected) = namespace_id {
                if id != expected {
                    return Err(
                        "worker binding does not match this customer's marmot namespace".into(),
                    );
                }
            }
            saw_namespace = true;
        }
    }
    if !saw_database || !saw_hosted || !saw_namespace {
        return Err("worker bindings are not verified".into());
    }
    Ok(())
}

fn worker_is_inactive(settings: &serde_json::Value) -> Result<(), String> {
    let bindings = settings
        .get("result")
        .and_then(|row| row.get("bindings"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "monitoring is still active".to_string())?;
    let mut watchdog = None;
    let mut alerts = None;
    for binding in bindings {
        if binding.get("type").and_then(serde_json::Value::as_str) != Some("plain_text") {
            continue;
        }
        let name = binding.get("name").and_then(serde_json::Value::as_str);
        let text = binding.get("text").and_then(serde_json::Value::as_str);
        if name == Some("WATCHDOG_ENABLED") {
            watchdog = text;
        }
        if name == Some("ALERTS_ENABLED") {
            alerts = text;
        }
    }
    if watchdog != Some("false") || alerts != Some("false") {
        return Err("monitoring is still active".into());
    }
    Ok(())
}

fn database_id_in_config(config: &str) -> Result<String, String> {
    let marker = "database_id = \"";
    let start = config
        .find(marker)
        .ok_or_else(|| "wrangler config does not name this customer's database".to_string())?;
    let rest = &config[start + marker.len()..];
    let end = rest
        .find('"')
        .ok_or_else(|| "wrangler config does not name this customer's database".to_string())?;
    let id = &rest[..end];
    if !database_id_ok(id) || production_database_id(id) {
        return Err(production_refusal());
    }
    Ok(id.to_string())
}

fn plan_from_offboard(plan: &OffboardPlan) -> Result<ProvisionPlan, String> {
    if plan.delete.len() != 3 {
        return Err("offboarding does not name the customer's three resources".into());
    }
    let provision = plan_provision(&plan.customer_id, "Offboard")?;
    if provision.worker_name != plan.delete[0]
        || provision.d1_name != plan.delete[1]
        || provision.marmot_namespace != plan.delete[2]
    {
        return Err(production_refusal());
    }
    Ok(provision)
}

fn deletion_targets(
    plan: &ProvisionPlan,
    record: &StackRecord,
) -> Result<Vec<CloudResource>, String> {
    let wanted = [
        (ResourceKind::Database, plan.d1_name.as_str()),
        (ResourceKind::Worker, plan.worker_name.as_str()),
        (ResourceKind::Namespace, plan.marmot_namespace.as_str()),
    ];
    if record.resources.len() != wanted.len() {
        return Err("the stack record does not match the plan".into());
    }
    let mut owned = Vec::with_capacity(wanted.len());
    for (kind, name) in wanted {
        let resource = record
            .resources
            .iter()
            .find(|item| item.kind == kind && item.name == name)
            .ok_or_else(|| "the stack record does not match the plan".to_string())?;
        if resource.present && resource.id.is_empty() {
            return Err("the stack record does not match the plan".into());
        }
        owned.push(resource.clone());
    }
    Ok(owned)
}

fn fence_plan(plan: &ProvisionPlan) -> Result<(), String> {
    if production_worker(&plan.worker_name)
        || production_database_name(&plan.d1_name)
        || production_worker(&plan.marmot_namespace)
        || plan.customer_id == "watchdog"
        || plan.customer_id == "nostr-watchdog"
    {
        Err(production_refusal())
    } else {
        Ok(())
    }
}

fn fence_resource(resource: &CloudResource) -> Result<(), String> {
    let blocked = match resource.kind {
        ResourceKind::Worker => production_worker(&resource.name),
        ResourceKind::Database => {
            production_database_name(&resource.name) || production_database_id(&resource.id)
        }
        ResourceKind::Namespace => {
            production_namespace_id(&resource.id) || production_worker(&resource.name)
        }
    };
    if blocked {
        Err(production_refusal())
    } else {
        Ok(())
    }
}

fn production_worker(name: &str) -> bool {
    PRODUCTION_WORKERS.contains(&name)
}

fn production_database_name(name: &str) -> bool {
    PRODUCTION_DATABASE_NAMES.contains(&name)
}

fn production_database_id(id: &str) -> bool {
    id == PRODUCTION_DATABASE_ID
}

fn production_namespace_id(id: &str) -> bool {
    id == PRODUCTION_NAMESPACE_ID
}

fn production_marker(text: &str) -> bool {
    production_worker(text)
        || production_database_name(text)
        || production_database_id(text)
        || production_namespace_id(text)
        || text.contains(PRODUCTION_DATABASE_ID)
        || text.contains(PRODUCTION_NAMESPACE_ID)
}

fn production_refusal() -> String {
    "this operation cannot target the internal production installation".to_string()
}

fn account_id_ok(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn database_id_ok(id: &str) -> bool {
    (32..=36).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

fn kind_label(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::Worker => "worker",
        ResourceKind::Database => "database",
        ResourceKind::Namespace => "namespace",
    }
}

fn guard_call(call: AccountCall) -> Result<AccountCall, String> {
    if production_marker(&call.path) || call.body.as_deref().is_some_and(production_marker) {
        return Err(production_refusal());
    }
    if let Some(script) = call.path.split("/workers/scripts/").nth(1) {
        let name = script.split(['/', '?']).next().unwrap_or(script);
        if production_worker(name) {
            return Err(production_refusal());
        }
    }
    Ok(call)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SanitizedDiagnostic {
    pub customer_id: String,
    pub worker_name: String,
    pub monitor_count: usize,
    pub note: String,
}

pub fn diagnostic(
    plan: &ProvisionPlan,
    monitor_count: usize,
    note: &str,
) -> Result<SanitizedDiagnostic, String> {
    if monitor_count > LIMITS.max_monitors {
        return Err("monitor count is outside the hosted cap".into());
    }
    Ok(SanitizedDiagnostic {
        customer_id: plan.customer_id.clone(),
        worker_name: plan.worker_name.clone(),
        monitor_count,
        note: sanitize_text(note, 180),
    })
}

/// A redirect a hosted probe would have to judge if it followed one. Hosted
/// probes do not follow redirects. This still refuses a private, metadata, or
/// other-host location.
pub fn hosted_redirect_target(current: &str, location: &str) -> Result<(), String> {
    let base = assert_probe_url(
        current,
        UrlPolicy {
            allow_hosts: &[host_of(current)?],
            private_network: false,
        },
    )
    .map_err(|error| error.message.to_string())?;
    let next = base
        .join(location)
        .map_err(|_| "redirect target is invalid".to_string())?;
    assert_probe_url(
        next.as_str(),
        UrlPolicy {
            allow_hosts: &[host_of(current)?],
            private_network: false,
        },
    )
    .map(|_| ())
    .map_err(|error| error.message.to_string())
}

fn host_of(url: &str) -> Result<&str, String> {
    let start = url
        .find("://")
        .map(|index| index + 3)
        .ok_or_else(|| "redirect target is invalid".to_string())?;
    let rest = &url[start..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    if host.is_empty() || host.contains('@') {
        return Err("redirect target is invalid".into());
    }
    Ok(host)
}

fn customer_ok(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && id != "watchdog"
        && id != "nostr-watchdog"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::url_policy::{is_blocked_address, resolved_addresses_allowed};
    use std::net::{IpAddr, Ipv4Addr};

    struct RecordingSchema {
        applied: Vec<String>,
        fail: Option<&'static str>,
        calls: u32,
    }

    impl SchemaTarget for RecordingSchema {
        fn applied_ids(&mut self) -> Result<Vec<String>, String> {
            self.calls = self.calls.saturating_add(1);
            Ok(self.applied.clone())
        }

        fn apply_migration(&mut self, id: &str, sql: &str) -> Result<(), String> {
            self.calls = self.calls.saturating_add(1);
            if sql.is_empty() {
                return Err("schema_unsupported".into());
            }
            if self.fail == Some(id) {
                return Err(format!("migration {id} was not applied"));
            }
            self.applied.push(id.to_string());
            Ok(())
        }
    }

    fn catalog(plan: &ProvisionPlan, kind: &str, extra: &str) -> String {
        let sender = plan
            .credentials
            .iter()
            .find(|item| item.purpose == CredentialPurpose::Sender)
            .unwrap();
        let enable = plan
            .credentials
            .iter()
            .find(|item| item.purpose == CredentialPurpose::Enable)
            .unwrap();
        let target = plan
            .credentials
            .iter()
            .find(|item| item.purpose == CredentialPurpose::Target)
            .unwrap();
        format!(
            r#"{{"version":1,"projects":[{{"id":"shop","name":"Shop","senderSecret":"{}"}}],"monitors":[{{"id":"shop-api","project":"shop","name":"Shop API","kind":"{kind}","enableVar":"{}","severity":"warning"{extra},"http":{{"urlVar":"{}","path":"/ready"}}}}]}}"#,
            sender.id, enable.id, target.id
        )
    }

    #[test]
    fn a_dry_run_names_a_dedicated_stack_and_does_not_create_it() {
        let plan = plan_provision("ada", "Ada").unwrap();
        assert_eq!(plan.worker_name, "watchdog-ada");
        assert_eq!(plan.d1_name, "watchdog-ada-db");
        assert_eq!(plan.marmot_namespace, "watchdog-ada-marmot");
        assert!(!plan.creates_resources);
        assert!(!plan.invited);
        assert!(!plan.private_network);
        assert!(plan.hosted_instance);
        assert_ne!(plan.worker_name, "watchdog");
        let rendered = format!("{plan:?}{}", plan.terms);
        assert!(!rendered.contains("nsec1"));
        assert!(apply_provision(&plan)
            .unwrap_err()
            .contains("does not create"));
        assert!(plan_provision("watchdog", "Production").is_err());
        assert!(plan_provision("Ada", "Ada").is_err());
    }

    #[test]
    fn five_customers_stay_isolated_and_a_sixth_is_refused() {
        let plans = plan_assisted_beta(&["ada", "bea", "cy", "dax", "emi"]).unwrap();
        assert_eq!(plans.len(), 5);
        assert!(plan_assisted_beta(&["ada", "bea", "cy", "dax", "emi", "fay"]).is_err());
        let ada = &plans[0];
        let bea = &plans[1];
        assert!(ada
            .credentials
            .iter()
            .all(|item| !bea.credentials.iter().any(|other| other.id == item.id)));
        let foreign = catalog(bea, "http", "");
        let error = validate_customer_catalog(ada, &foreign).unwrap_err();
        assert!(
            error.contains("not issued") || error.contains("not an issued"),
            "{error}"
        );
        assert!(!error.contains("nsec1"));
    }

    #[test]
    fn a_customer_catalog_is_an_allowlist_and_keeps_unrestricted_kinds_off() {
        let plan = plan_provision("ada", "Ada").unwrap();
        validate_customer_catalog(&plan, &catalog(&plan, "http", "")).unwrap();
        let probe = plan
            .credentials
            .iter()
            .find(|item| item.purpose == CredentialPurpose::Probe)
            .unwrap();
        let sender = &plan.credentials[0].id;
        let enable = &plan.credentials[1].id;
        let target = &plan.credentials[2].id;
        let document = format!(
            r#"{{"version":1,"projects":[{{"id":"shop","name":"Shop","senderSecret":"{sender}"}}],"monitors":[{{"id":"shop-api","project":"shop","name":"Shop API","kind":"http_json","enableVar":"{enable}","severity":"warning","http":{{"urlVar":"{target}","path":"/ready","bearerSecret":"{probe}","predicates":[{{"pointer":"/status","equals":"ready"}}]}}}}]}}"#,
            probe = probe.id
        );
        validate_customer_catalog(&plan, &document).unwrap();

        let swapped = document.replace(&probe.id, sender);
        let error = validate_customer_catalog(&plan, &swapped).unwrap_err();
        assert!(
            error.contains("credential_purpose_mismatch") || error.contains("probe"),
            "{error}"
        );
        let mistyped = document.replace(&probe.id, enable);
        let error = validate_customer_catalog(&plan, &mistyped).unwrap_err();
        assert!(error.contains("credential_purpose_mismatch"), "{error}");

        let harmless = catalog(&plan, "http", "").replace(target, "shop-ready");
        let error = validate_customer_catalog(&plan, &harmless).unwrap_err();
        assert!(
            error.contains("not issued") || error.contains("not an issued"),
            "{error}"
        );
        assert!(!error.contains("password"));

        for kind in ["tcp", "dns", "tls_expiry", "nostr_relay", "blossom"] {
            let document = format!(
                r#"{{"version":1,"projects":[{{"id":"shop","name":"Shop","senderSecret":"{sender}"}}],"monitors":[{{"id":"shop-api","project":"shop","name":"Shop API","kind":"{kind}","enableVar":"{enable}","severity":"warning","tcp":{{"addressVar":"{target}"}}}}]}}"#
            );
            assert!(
                validate_customer_catalog(&plan, &document).is_err(),
                "{kind} was accepted"
            );
        }

        let layer = r#"{"version":1,"layer":"operator","projects":[],"monitors":[]}"#;
        assert!(validate_customer_catalog(&plan, layer)
            .unwrap_err()
            .contains("operator layer"));
        let trusted = r#"{"version":1,"projects":[{"id":"shop","name":"Shop","senderSecret":"SHOP_BOT_NSEC"}],"monitors":[{"id":"shop-api","project":"shop","name":"Shop API","kind":"tcp","enableVar":"ENABLE_SHOP","severity":"warning","tcp":{"addressVar":"SHOP_ADDRESS"}}]}"#;
        validate_catalog(trusted, Runtime::Native, CatalogTrust::SelfHosted).unwrap();
        assert!(validate_customer_catalog(&plan, trusted).is_err());
    }

    #[test]
    fn hosted_caps_cover_size_frequency_concurrency_and_fanout() {
        assert!(!request_body_allowed(1));
        assert!(request_body_allowed(0));
        assert!(admit_probe(1).is_ok());
        assert!(admit_probe(2).is_err());
        let one = local_cost(5, 60, 1).unwrap();
        assert_eq!(one.checks_per_day, 5 * 1_440);
        let five = five_customer_lower_bound(one);
        assert_eq!(five.checks_per_day, one.checks_per_day * 5);
        assert!(local_cost(21, 60, 1).is_err());
        assert!(local_cost(5, 30, 1).is_err());
        assert!(local_cost(5, 60, 4).is_err());

        let plan = plan_provision("ada", "Ada").unwrap();
        let fast = catalog(&plan, "http", r#","intervalSeconds":30"#);
        assert!(validate_customer_catalog(&plan, &fast)
            .unwrap_err()
            .contains("frequent"));
        let sender = &plan.credentials[0].id;
        let enable = &plan.credentials[1].id;
        let target = &plan.credentials[2].id;
        let huge = format!(
            r#"{{"version":1,"projects":[{{"id":"shop","name":"Shop","senderSecret":"{sender}"}}],"monitors":[{{"id":"shop-api","project":"shop","name":"Shop API","kind":"http","enableVar":"{enable}","severity":"warning","http":{{"urlVar":"{target}","path":"/ready","maxBytes":1048576}}}}]}}"#
        );
        assert!(validate_customer_catalog(&plan, &huge)
            .unwrap_err()
            .contains("response"));
        let mut monitors = String::new();
        for index in 0..21 {
            if index > 0 {
                monitors.push(',');
            }
            monitors.push_str(&format!(
                r#"{{"id":"shop-{index}","project":"shop","name":"Shop {index}","kind":"http","enableVar":"{enable}","severity":"warning","http":{{"urlVar":"{target}","path":"/ready"}}}}"#
            ));
        }
        let crowded = format!(
            r#"{{"version":1,"projects":[{{"id":"shop","name":"Shop","senderSecret":"{sender}"}}],"monitors":[{monitors}]}}"#
        );
        assert!(validate_customer_catalog(&plan, &crowded)
            .unwrap_err()
            .contains("too many"));
    }

    #[test]
    fn outbound_policy_blocks_rebinding_metadata_and_redirects() {
        for host in [
            "127.0.0.1",
            "10.1.2.3",
            "169.254.169.254",
            "192.168.0.1",
            "172.16.0.1",
            "::1",
            "fe80::1",
            "fd00::1",
            "2130706433",
            "::ffff:169.254.169.254",
        ] {
            assert!(is_blocked_address(host), "{host} was allowed");
        }
        assert!(assert_probe_url(
            "https://metadata.google.internal/",
            UrlPolicy {
                allow_hosts: &["metadata.google.internal"],
                private_network: false,
            },
        )
        .is_err());
        let public = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));
        let metadata = IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254));
        assert!(!resolved_addresses_allowed(&[metadata], false));
        assert!(!resolved_addresses_allowed(&[public, metadata], false));
        assert!(hosted_redirect_target(
            "https://shop.example/ready",
            "https://169.254.169.254/latest"
        )
        .is_err());
        assert!(hosted_redirect_target(
            "https://shop.example/ready",
            "https://other.example/ready"
        )
        .is_err());
        assert!(hosted_redirect_target(
            "https://shop.example/ready",
            "https://user:secret@shop.example/ready"
        )
        .is_err());
        hosted_redirect_target("https://shop.example/ready", "/health").unwrap();
    }

    #[test]
    fn recovery_does_not_restore_a_conversation_or_a_stale_snapshot() {
        assert_eq!(
            plan_upgrade(&["0015", "0016"], &["0015", "0016", "0017"]).unwrap(),
            vec!["0017".to_string()]
        );
        assert_eq!(
            plan_upgrade(&["0015", "0016"], &["0015", "0016"]).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            plan_upgrade(&["0016"], &["0015", "0016"]).unwrap_err(),
            "schema_unsupported"
        );
        assert_eq!(
            plan_upgrade(&["0015", "0099"], &["0015", "0016"]).unwrap_err(),
            "schema_unsupported"
        );
        assert!(restore_conversation("mls-snapshot").is_err());
        assert!(restore_cryptographic_snapshot("old-epoch").is_err());
        let manifest = backup_manifest();
        assert!(manifest.excludes.contains(&"Marmot conversation"));
        assert!(manifest.excludes.contains(&"cryptographic snapshot"));
        assert!(!manifest.includes.contains(&"nsec"));
    }

    #[test]
    fn offboarding_and_diagnostics_are_sanitized_and_not_executed() {
        let plan = plan_provision("ada", "Ada").unwrap();
        let document = catalog(&plan, "http", "");
        let offboard = plan_offboard(&plan, &document).unwrap();
        assert!(!offboard.executed);
        assert_eq!(offboard.retention_days, 14);
        assert_eq!(offboard.delete.len(), 3);
        assert!(!offboard.export_catalog.contains("nsec1"));
        let record = status_provision(&plan, &mut MemoryAccount::default()).unwrap();
        let export = paused_export("ada");
        assert!(execute_offboard(
            &offboard,
            &record,
            &mut MemoryAccount::default(),
            false,
            &export,
            &["0001_init"],
        )
        .unwrap_err()
        .contains("does not delete"));
        let note = "probe failed authorization: Bearer nsec1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq";
        let report = diagnostic(&plan, 1, note).unwrap();
        assert_eq!(report.customer_id, "ada");
        assert!(!report.note.contains("nsec1"));
        assert!(!report.note.contains("Bearer"));
        assert!(diagnostic(&plan, 21, "ok").is_err());
    }

    const CONVERSATION: &str = "conversation-body-9f3c2a7e1b";
    const SNAPSHOT: &str = "snapshot-body-9f3c2a7e1b";

    #[test]
    fn backup_drops_a_conversation_and_a_snapshot_and_restore_refuses_both() {
        let plan = plan_provision("ada", "Ada").unwrap();
        let document = catalog(&plan, "http", "");
        let backup = prepare_backup(
            &plan,
            BackupParts {
                catalog: &document,
                check_history_count: 12,
                schema: &["0001_init"],
                conversation: Some(CONVERSATION),
                cryptographic_snapshot: Some(SNAPSHOT),
            },
        )
        .unwrap();
        assert_eq!(backup.check_history_count, 12);
        assert_eq!(backup.schema, vec!["0001_init".to_string()]);
        assert!(backup.excluded.contains(&"Marmot conversation"));
        assert!(backup.excluded.contains(&"cryptographic snapshot"));
        let stored = backup_document(&backup);
        assert!(!stored.contains(CONVERSATION), "{stored}");
        assert!(!stored.contains(SNAPSHOT), "{stored}");
        assert!(!format!("{backup:?}").contains(CONVERSATION));
        let restored = restore_backup(&plan, &stored, &["0001_init", "0002_hardening"]).unwrap();
        assert_eq!(restored.catalog, document);
        assert_eq!(restored.check_history_count, 12);
        assert_eq!(
            restored.pending_migrations,
            vec!["0002_hardening".to_string()]
        );
        assert!(!restored.wrote_database);
        assert!(!restored.restored_conversation);
        assert!(!restored.restored_cryptographic_snapshot);
        assert!(!format!("{restored:?}").contains(CONVERSATION));
        assert!(!format!("{restored:?}").contains(SNAPSHOT));

        let with_conversation = stored.replace(
            "\"excluded\"",
            &format!("\"conversation\":\"{CONVERSATION}\",\"excluded\""),
        );
        let error = restore_backup(&plan, &with_conversation, &["0001_init"]).unwrap_err();
        assert!(error.contains("not portable"), "{error}");
        assert!(!error.contains(CONVERSATION), "{error}");

        let with_snapshot = stored.replace(
            "\"excluded\"",
            &format!("\"cryptographicSnapshot\":\"{SNAPSHOT}\",\"excluded\""),
        );
        let error = restore_backup(&plan, &with_snapshot, &["0001_init"]).unwrap_err();
        assert!(error.contains("not copied"), "{error}");
        assert!(!error.contains(SNAPSHOT), "{error}");

        let smuggled = document.replace("Shop API", SNAPSHOT);
        let error = prepare_backup(
            &plan,
            BackupParts {
                catalog: &smuggled,
                check_history_count: 0,
                schema: &["0001_init"],
                conversation: None,
                cryptographic_snapshot: Some(SNAPSHOT),
            },
        )
        .unwrap_err();
        assert_eq!(error, "backup refuses a cryptographic snapshot");
        assert!(!error.contains(SNAPSHOT));
    }

    #[test]
    fn restore_keeps_another_customer_and_key_material_out() {
        let ada = plan_provision("ada", "Ada").unwrap();
        let bea = plan_provision("bea", "Bea").unwrap();
        let foreign = catalog(&bea, "http", "");
        let backup = prepare_backup(
            &bea,
            BackupParts {
                catalog: &foreign,
                check_history_count: 1,
                schema: &["0001_init", "0002_hardening"],
                conversation: None,
                cryptographic_snapshot: None,
            },
        )
        .unwrap();
        let error = restore_backup(
            &ada,
            &backup_document(&backup),
            &["0001_init", "0002_hardening"],
        )
        .unwrap_err();
        assert!(
            error.contains("not issued") || error.contains("not an issued"),
            "{error}"
        );
        let nsec = "nsec1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq";
        let leaked = catalog(&ada, "http", "").replace("Shop API", nsec);
        let error = prepare_backup(
            &ada,
            BackupParts {
                catalog: &leaked,
                check_history_count: 0,
                schema: &["0001_init"],
                conversation: None,
                cryptographic_snapshot: None,
            },
        )
        .unwrap_err();
        assert_eq!(error, "backup refuses key material");
        assert!(!error.contains("nsec1"));
        assert!(restore_backup(
            &ada,
            &format!("{{ \"catalog\": \"{nsec}\" }}"),
            &["0001_init"]
        )
        .is_err());
        let err = restore_backup(
            &ada,
            &format!(
                "{{\"catalog\":\"{nsec}\",\"checkHistoryCount\":0,\"schema\":[\"0001_init\"]}}"
            ),
            &["0001_init"],
        )
        .unwrap_err();
        assert!(!err.contains(nsec), "{err}");
    }

    #[test]
    fn upgrade_check_names_pending_ids_and_does_not_apply_or_restore() {
        let applied = ["0001_init", "0002_hardening"];
        let binary = ["0001_init", "0002_hardening", "0003_vendor_checks"];
        let check = check_upgrade(&applied, &binary, false).unwrap();
        assert_eq!(check.pending, vec!["0003_vendor_checks".to_string()]);
        assert!(!check.applies);
        assert!(!check.restores_cryptographic_state);
        assert!(check_upgrade(&applied, &applied, false)
            .unwrap()
            .pending
            .is_empty());
        assert_eq!(
            check_upgrade(&["0002_hardening"], &binary, false).unwrap_err(),
            "schema_unsupported"
        );
        assert_eq!(
            check_upgrade(&["0001_init", "0001_init"], &binary, false).unwrap_err(),
            "schema_unsupported"
        );
        assert_eq!(
            check_upgrade(&[""], &binary, false).unwrap_err(),
            "schema_unsupported"
        );
        assert_eq!(
            check_upgrade(&applied, &["0001_init", "0001_init"], false).unwrap_err(),
            "schema_unsupported"
        );
        let error = check_upgrade(&applied, &binary, true).unwrap_err();
        assert!(error.contains("not copied"), "{error}");
        assert!(!error.contains(SNAPSHOT));
        let fresh = check_upgrade(&[], &applied, false).unwrap();
        assert_eq!(
            fresh.pending,
            vec!["0001_init".to_string(), "0002_hardening".to_string()]
        );
        assert!(!fresh.applies);
        assert!(prepare_backup(
            &plan_provision("ada", "Ada").unwrap(),
            BackupParts {
                catalog: &catalog(&plan_provision("ada", "Ada").unwrap(), "http", ""),
                check_history_count: 403_201,
                schema: &["0001_init"],
                conversation: None,
                cryptographic_snapshot: None,
            },
        )
        .is_err());
    }

    #[test]
    fn quota_fixture_scales_recorded_samples_and_leaves_the_rest_unmeasured() {
        let estimate = estimate_quota(&QuotaFixture {
            monitors: 5,
            interval_seconds: 60,
            fanout: 1,
            samples: vec![
                QuotaSample {
                    dimension: QuotaDimension::D1Reads,
                    one_instance: 21_600,
                },
                QuotaSample {
                    dimension: QuotaDimension::D1Writes,
                    one_instance: 14_400,
                },
            ],
        })
        .unwrap();
        assert_eq!(estimate.checks_per_day, 7_200);
        assert_eq!(estimate.five_customer_checks_per_day, 36_000);
        assert_eq!(estimate.retention_rows, 7_200 * 14);
        assert_eq!(estimate.five_customer_retention_rows, 7_200 * 14 * 5);
        assert!(!estimate.invoice);
        assert_eq!(estimate.source, "fixture");
        assert_eq!(estimate.measured.len(), 2);
        assert_eq!(estimate.measured[0].five_instances, 21_600 * 5);
        assert_eq!(estimate.measured[1].five_instances, 14_400 * 5);
        for missing in [
            QuotaDimension::WorkerInvocations,
            QuotaDimension::CpuMs,
            QuotaDimension::IndexBytes,
            QuotaDimension::DurableObjectRequests,
            QuotaDimension::MarmotSync,
            QuotaDimension::SealedSnapshotBytes,
            QuotaDimension::LogEvents,
            QuotaDimension::AccountLimits,
        ] {
            assert!(estimate.unmeasured.contains(&missing), "{missing:?}");
        }
        assert!(estimate_quota(&QuotaFixture {
            monitors: 21,
            interval_seconds: 60,
            fanout: 1,
            samples: Vec::new(),
        })
        .is_err());
        assert!(estimate_quota(&QuotaFixture {
            monitors: 5,
            interval_seconds: 60,
            fanout: 1,
            samples: vec![
                QuotaSample {
                    dimension: QuotaDimension::CpuMs,
                    one_instance: 1,
                },
                QuotaSample {
                    dimension: QuotaDimension::CpuMs,
                    one_instance: 2,
                },
            ],
        })
        .is_err());
        let saturated = estimate_quota(&QuotaFixture {
            monitors: 1,
            interval_seconds: 60,
            fanout: 1,
            samples: vec![QuotaSample {
                dimension: QuotaDimension::SealedSnapshotBytes,
                one_instance: u64::MAX,
            }],
        })
        .unwrap();
        assert_eq!(saturated.measured[0].five_instances, u64::MAX);
        assert!(!saturated.invoice);
    }

    struct Isolated {
        catalog: String,
        pending: Vec<String>,
        writes: u32,
    }

    impl RestoreTarget for Isolated {
        fn replace_catalog(&mut self, catalog: &str) -> Result<(), String> {
            self.catalog = catalog.to_string();
            self.writes += 1;
            Ok(())
        }

        fn apply_pending(&mut self, pending: &[String]) -> Result<(), String> {
            self.pending = pending.to_vec();
            self.writes += 1;
            Ok(())
        }
    }

    #[test]
    fn execution_creates_only_the_customer_stack_and_can_resume() {
        let plan = plan_provision("ada", "Ada").unwrap();
        let mut account = MemoryAccount::default();
        let inspected = status_provision(&plan, &mut account).unwrap();
        assert!(!inspected.applied);
        assert_eq!(account.creates, 0);
        assert_eq!(account.resource_count(), 0);

        account.fail_next_create(ResourceKind::Namespace);
        let error = execute_provision(&plan, &mut account).unwrap_err();
        assert!(error.contains("watchdog-ada-marmot"), "{error}");
        assert_eq!(account.creates, 2);
        assert_eq!(account.deletes, 0);

        let record = execute_provision(&plan, &mut account).unwrap();
        assert!(record.applied);
        assert_eq!(account.creates, 3);
        assert_eq!(account.resource_count(), 3);
        let again = execute_provision(&plan, &mut account).unwrap();
        assert_eq!(account.creates, 3);
        assert_eq!(again.resources, record.resources);

        let mut production = plan.clone();
        production.worker_name = "watchdog".to_string();
        let error = execute_provision(&production, &mut account).unwrap_err();
        assert!(error.contains("internal production"), "{error}");
        assert_eq!(account.creates, 3);
        assert_eq!(account.deletes, 0);

        production.worker_name = plan.worker_name.clone();
        production.d1_name = "nostr-watchdog".to_string();
        assert!(execute_provision(&production, &mut account).is_err());
        assert_eq!(account.creates, 3);

        let production_database = "fbb00d08-4cd1-40a3-a4c5-437a439c1a09";
        account
            .resources
            .iter_mut()
            .find(|item| item.kind == ResourceKind::Database)
            .unwrap()
            .id = production_database.to_string();
        let error = execute_provision(&plan, &mut account).unwrap_err();
        assert!(error.contains("internal production"), "{error}");
        assert_eq!(account.deletes, 0);
        let restored = record
            .resources
            .iter()
            .find(|item| item.kind == ResourceKind::Database)
            .unwrap()
            .id
            .clone();
        account
            .resources
            .iter_mut()
            .find(|item| item.kind == ResourceKind::Database)
            .unwrap()
            .id = restored;

        let mut other = record.clone();
        other.customer_id = "bea".to_string();
        assert!(destroy_provision(&plan, &other, &mut account, true).is_err());
        assert_eq!(account.deletes, 0);
        assert!(destroy_provision(&plan, &record, &mut account, false).is_err());
        assert_eq!(account.deletes, 0);
        destroy_provision(&plan, &record, &mut account, true).unwrap();
        assert_eq!(account.deletes, 3);
        assert_eq!(account.resource_count(), 0);
    }

    #[test]
    fn a_customer_upgrade_applies_sql_and_stops_when_a_statement_fails() {
        let plan = plan_provision("ada", "Ada").unwrap();
        let mut account = MemoryAccount::default();
        let mut record = execute_provision(&plan, &mut account).unwrap();
        let binary = [
            ("0001_init", "create one"),
            ("0002_hardening", "create two"),
        ];
        let mut target = RecordingSchema {
            applied: Vec::new(),
            fail: Some("0002_hardening"),
            calls: 0,
        };
        let error =
            apply_customer_schema(&plan, &mut record, &binary, &mut target, false).unwrap_err();
        assert!(error.contains("0002_hardening"), "{error}");
        assert_eq!(record.schema, vec!["0001_init"]);
        assert_eq!(target.applied, vec!["0001_init"]);

        target.fail = None;
        let applied =
            apply_customer_schema(&plan, &mut record, &binary, &mut target, false).unwrap();
        assert!(applied.applies);
        assert!(!applied.restores_cryptographic_state);
        assert_eq!(record.schema, vec!["0001_init", "0002_hardening"]);
        let again = apply_customer_schema(&plan, &mut record, &binary, &mut target, false).unwrap();
        assert!(!again.applies);
        assert!(apply_customer_schema(&plan, &mut record, &binary, &mut target, true).is_err());
        assert_eq!(record.schema.len(), 2);

        let mut blocked = plan.clone();
        blocked.d1_name = "nostr-watchdog".to_string();
        let calls = target.calls;
        assert!(apply_customer_schema(&blocked, &mut record, &binary, &mut target, false).is_err());
        assert_eq!(target.calls, calls);
        assert_eq!(record.schema.len(), 2);
    }

    #[test]
    fn upgrade_and_restore_run_on_the_customer_stack_only() {
        let plan = plan_provision("ada", "Ada").unwrap();
        let mut account = MemoryAccount::default();
        let mut record = execute_provision(&plan, &mut account).unwrap();
        let binary = ["0001_init", "0002_hardening"];
        let applied = execute_upgrade(&plan, &mut record, &binary, false).unwrap();
        assert!(applied.applies);
        assert_eq!(record.schema, vec!["0001_init", "0002_hardening"]);
        assert!(
            !execute_upgrade(&plan, &mut record, &binary, false)
                .unwrap()
                .applies
        );
        assert!(execute_upgrade(&plan, &mut record, &binary, true).is_err());
        assert_eq!(record.schema.len(), 2);

        let document = catalog(&plan, "http", "");
        let backup = prepare_backup(
            &plan,
            BackupParts {
                catalog: &document,
                check_history_count: 4,
                schema: &["0001_init"],
                conversation: Some(CONVERSATION),
                cryptographic_snapshot: Some(SNAPSHOT),
            },
        )
        .unwrap();
        let stored = backup_document(&backup);
        assert!(stored.contains("\"version\":1"));
        assert!(!stored.contains(CONVERSATION));
        let mut isolated = Isolated {
            catalog: String::new(),
            pending: Vec::new(),
            writes: 0,
        };
        let restored = restore_isolated(&plan, &record, &stored, &binary, &mut isolated).unwrap();
        assert!(restored.wrote_database);
        assert!(!restored.restored_conversation);
        assert!(!restored.restored_cryptographic_snapshot);
        assert_eq!(isolated.catalog, document);
        assert_eq!(isolated.pending, vec!["0002_hardening".to_string()]);
        assert_eq!(isolated.writes, 2);

        let mut poisoned = isolated.writes;
        let with_snapshot = stored.replace(
            "\"excluded\"",
            &format!("\"cryptographicSnapshot\":\"{SNAPSHOT}\",\"excluded\""),
        );
        assert!(restore_isolated(&plan, &record, &with_snapshot, &binary, &mut isolated).is_err());
        assert_eq!(isolated.writes, poisoned);
        poisoned = isolated.writes;
        let mut foreign = record.clone();
        foreign.resources[2].id = "b47d426a56c1400394b9006a7225c355".to_string();
        assert!(restore_isolated(&plan, &foreign, &stored, &binary, &mut isolated).is_err());
        assert_eq!(isolated.writes, poisoned);

        let stale = stored.replace("\"version\":1", "\"version\":2");
        let error = restore_backup(&plan, &stale, &binary).unwrap_err();
        assert_eq!(error, "backup version is not accepted");
    }

    #[test]
    fn wrangler_and_cloudflare_calls_omit_the_production_installation() {
        let plan = plan_provision("ada", "Ada").unwrap();
        let command = wrangler_d1_create(&plan).unwrap();
        assert_eq!(command.args[2], "watchdog-ada-db");
        let mut ran = false;
        run_wrangler(&command, false, &mut |_| {
            ran = true;
            Ok(())
        })
        .unwrap();
        assert!(!ran);
        run_wrangler(&command, true, &mut |args| {
            ran = args[2] == "watchdog-ada-db";
            Ok(())
        })
        .unwrap();
        assert!(ran);
        let mut blocked = plan.clone();
        blocked.d1_name = "nostr-watchdog".to_string();
        assert!(wrangler_d1_create(&blocked).is_err());
        let config = customer_wrangler_toml(
            &plan,
            "0123456789abcdef0123456789abcdef",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            false,
        )
        .unwrap();
        let apply = wrangler_d1_migrations_apply(&plan, "customer.toml", &config).unwrap();
        assert_eq!(apply.args[3], "watchdog-ada-db");
        assert!(apply.args.iter().any(|arg| arg == "--remote"));
        assert!(wrangler_d1_migrations_apply(&plan, "wrangler.production.toml", &config).is_err());
        let production = config.replace(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "fbb00d08-4cd1-40a3-a4c5-437a439c1a09",
        );
        assert!(wrangler_d1_migrations_apply(&plan, "customer.toml", &production).is_err());
        let sql =
            wrangler_d1_export(&plan, "customer.toml", &config, "/tmp/watchdog-ada.sql").unwrap();
        assert_eq!(sql.args[2], "watchdog-ada-db");
        assert!(sql.args.iter().any(|arg| arg == "--output"));
        assert!(
            wrangler_d1_export(&plan, "wrangler.production.toml", &config, "/tmp/out.sql").is_err()
        );
        assert!(
            wrangler_d1_export(&plan, "customer.toml", &production, "/tmp/watchdog-ada.sql")
                .is_err()
        );
        let execute = wrangler_d1_execute_file(
            &plan,
            "customer.toml",
            &config,
            "/tmp/watchdog-restore-ada.sql",
        )
        .unwrap();
        assert!(execute.args.iter().any(|arg| arg == "--file"));
        assert!(execute.args.iter().any(|arg| arg == "--remote"));
        assert!(wrangler_d1_execute_file(
            &plan,
            "wrangler.production.toml",
            &config,
            "/tmp/watchdog-restore-ada.sql"
        )
        .is_err());
        let mut calls = 0;
        let blocked_command = WranglerCommand {
            args: vec!["d1".into(), "create".into(), "nostr-watchdog".into()],
        };
        assert!(run_wrangler(&blocked_command, true, &mut |_| {
            calls += 1;
            Ok(())
        })
        .is_err());
        assert_eq!(calls, 0);

        let account = "9f65435f3bc2df9dee3cb9aeb02da2f4";
        let call = cloudflare_d1_create(account, &plan.d1_name).unwrap();
        assert_eq!(call.method, "POST");
        assert!(call.path.contains(account));
        assert_eq!(call.body.as_deref(), Some("{\"name\":\"watchdog-ada-db\"}"));
        assert!(cloudflare_d1_create(account, "nostr-watchdog").is_err());
        let toml =
            customer_wrangler_toml(&plan, account, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", false)
                .unwrap();
        assert!(toml.contains("name = \"watchdog-ada\""));
        assert!(toml.contains("database_name = \"watchdog-ada-db\""));
        assert!(toml.contains("HOSTED_INSTANCE = \"true\""));
        assert!(toml.contains("WATCHDOG_ENABLED = \"false\""));
        assert!(toml.contains("new_sqlite_classes = [\"MarmotSender\"]"));
        assert!(toml.contains("OPERATOR_TOKEN"));
        assert!(!toml.contains("fbb00d08-4cd1-40a3-a4c5-437a439c1a09"));
        assert!(!toml.contains("b47d426a56c1400394b9006a7225c355"));
        assert!(!toml.contains("transferred_classes"));
        assert!(!toml.contains("CONVERSATION_MODE"));
        assert!(!toml.contains("custom_domain"));
        assert!(!toml.contains("SFS_BOT_NSEC"));
        assert!(customer_wrangler_toml(
            &plan,
            account,
            "fbb00d08-4cd1-40a3-a4c5-437a439c1a09",
            false,
        )
        .is_err());
        let active =
            customer_wrangler_toml(&plan, account, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", true)
                .unwrap();
        assert!(active.contains("WATCHDOG_ENABLED = \"true\""));
        assert!(active.contains("ALERTS_ENABLED = \"false\""));
    }

    struct StubInvoker {
        responses: std::collections::VecDeque<serde_json::Value>,
        calls: Vec<AccountCall>,
    }

    impl CloudflareInvoker for StubInvoker {
        fn invoke(
            &mut self,
            _account_id: &str,
            call: &AccountCall,
        ) -> Result<serde_json::Value, String> {
            self.calls.push(call.clone());
            self.responses
                .pop_front()
                .ok_or_else(|| "no stub response".to_string())
        }
    }

    #[test]
    fn cloudflare_account_creates_and_looks_up_d1() {
        let plan = plan_provision("ada", "Ada").unwrap();
        let account_id = "9f65435f3bc2df9dee3cb9aeb02da2f4";
        let mut invoker = StubInvoker {
            responses: std::collections::VecDeque::from([
                serde_json::json!({ "success": true, "result": [] }),
                serde_json::json!({
                    "success": true,
                    "result": { "uuid": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "name": plan.d1_name }
                }),
                serde_json::json!({
                    "success": true,
                    "result": [{ "uuid": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "name": plan.d1_name }]
                }),
            ]),
            calls: Vec::new(),
        };
        let mut account = CloudflareAccount::new(account_id, &mut invoker);
        assert!(account
            .lookup(ResourceKind::Database, &plan.d1_name)
            .unwrap()
            .is_none());
        let created = account
            .create(ResourceKind::Database, &plan.d1_name)
            .unwrap();
        assert_eq!(created.id, "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
        let found = account
            .lookup(ResourceKind::Database, &plan.d1_name)
            .unwrap()
            .unwrap();
        assert_eq!(found.id, created.id);
        assert_eq!(invoker.calls.len(), 3);
    }

    #[test]
    fn cloudflare_provision_persists_the_database_and_defers_the_worker() {
        let plan = plan_provision("ada", "Ada").unwrap();
        let account_id = "0123456789abcdef0123456789abcdef";
        let mut invoker = ScriptedAccount::new(account_id);
        let mut ledger = HostedLedger::default();
        let record = {
            let mut account = CloudflareAccount::new(account_id, &mut invoker);
            ledger.execute_with(&plan, &mut account).unwrap()
        };
        assert!(!record.applied);
        assert!(!record.monitoring);
        assert!(!record.bindings_verified);
        assert_eq!(record.account_id, account_id);
        let database_id = database_id_for_stack(&record, &plan).unwrap();
        assert_eq!(database_id, "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
        assert!(record
            .resources
            .iter()
            .any(|item| item.kind == ResourceKind::Worker && !item.present));
        assert_eq!(post_count(&invoker), 1);

        let again = {
            let mut account = CloudflareAccount::new(account_id, &mut invoker);
            ledger.execute_with(&plan, &mut account).unwrap()
        };
        assert_eq!(database_id_for_stack(&again, &plan).unwrap(), database_id);
        assert_eq!(post_count(&invoker), 1);

        invoker.workers.push(plan.worker_name.clone());
        invoker.namespaces.push((
            plan.marmot_namespace.clone(),
            "cccccccccccccccccccccccccccccccc".to_string(),
        ));
        invoker.hosted = true;
        let refreshed = {
            let mut account = CloudflareAccount::new(account_id, &mut invoker);
            let refreshed = ledger.refresh_cloudflare(&plan, &mut account).unwrap();
            account.verify_bindings(&plan, &refreshed).unwrap();
            refreshed
        };
        assert!(refreshed.applied);
        assert_eq!(refreshed.account_id, account_id);
        ledger.set_bindings_verified(&plan, true).unwrap();
        ledger.set_monitoring(&plan, true).unwrap();
        assert!(ledger.stack(&plan).unwrap().monitoring);
        invoker.watchdog_enabled = true;
        let active = {
            let mut account = CloudflareAccount::new(account_id, &mut invoker);
            ledger.destroy_with(&plan, true, &mut account).unwrap_err()
        };
        assert!(active.contains("monitoring"), "{active}");
        assert_eq!(invoker.databases.len(), 1);
        invoker.watchdog_enabled = false;
        ledger.set_monitoring(&plan, false).unwrap();
        invoker.watchdog_enabled = true;
        let live = {
            let mut account = CloudflareAccount::new(account_id, &mut invoker);
            ledger.destroy_with(&plan, true, &mut account).unwrap_err()
        };
        assert!(live.contains("monitoring"), "{live}");
        assert_eq!(invoker.databases.len(), 1);
        invoker.watchdog_enabled = false;

        let mut other = ScriptedAccount::new("abcdef0123456789abcdef0123456789");
        let wrong_account = {
            let mut other_account =
                CloudflareAccount::new("abcdef0123456789abcdef0123456789", &mut other);
            destroy_provision(&plan, &refreshed, &mut other_account, true).unwrap_err()
        };
        assert!(
            wrong_account.contains("different cloudflare account"),
            "{wrong_account}"
        );
        assert!(other.calls.iter().all(|call| !call.starts_with("DELETE")));
        let mut memory = MemoryAccount::default();
        let simulated = destroy_provision(&plan, &refreshed, &mut memory, true).unwrap_err();
        assert!(simulated.contains("memory ledger"), "{simulated}");
        assert_eq!(memory.deletes, 0);

        invoker.fail_worker_delete = true;
        let interrupted = {
            let mut account = CloudflareAccount::new(account_id, &mut invoker);
            ledger.destroy_with(&plan, true, &mut account).unwrap_err()
        };
        assert!(
            interrupted.contains("worker delete failed"),
            "{interrupted}"
        );
        assert!(invoker.databases.is_empty());
        assert_eq!(invoker.workers, vec![plan.worker_name.clone()]);
        invoker.fail_worker_delete = false;
        {
            let mut account = CloudflareAccount::new(account_id, &mut invoker);
            ledger.destroy_with(&plan, true, &mut account).unwrap();
        }
        assert!(invoker.workers.is_empty());
        assert!(invoker.namespaces.is_empty());
        assert!(ledger.stack(&plan).is_none());
    }

    fn post_count(invoker: &ScriptedAccount) -> usize {
        invoker
            .calls
            .iter()
            .filter(|call| call.starts_with("POST"))
            .count()
    }

    struct ScriptedAccount {
        account_id: String,
        databases: Vec<(String, String)>,
        workers: Vec<String>,
        namespaces: Vec<(String, String)>,
        hosted: bool,
        watchdog_enabled: bool,
        fail_worker_delete: bool,
        calls: Vec<String>,
    }

    impl ScriptedAccount {
        fn new(account_id: &str) -> Self {
            Self {
                account_id: account_id.to_string(),
                databases: Vec::new(),
                workers: Vec::new(),
                namespaces: Vec::new(),
                hosted: false,
                watchdog_enabled: false,
                fail_worker_delete: false,
                calls: Vec::new(),
            }
        }
    }

    impl CloudflareInvoker for ScriptedAccount {
        fn invoke(
            &mut self,
            account_id: &str,
            call: &AccountCall,
        ) -> Result<serde_json::Value, String> {
            if account_id != self.account_id || !call.path.contains(account_id) {
                return Err("wrong account".into());
            }
            self.calls.push(format!("{} {}", call.method, call.path));
            if call.method == "GET" && call.path.ends_with("/d1/database") {
                let result: Vec<_> = self
                    .databases
                    .iter()
                    .map(|(name, id)| serde_json::json!({ "name": name, "uuid": id }))
                    .collect();
                return Ok(serde_json::json!({ "success": true, "result": result }));
            }
            if call.method == "POST" && call.path.ends_with("/d1/database") {
                let body: serde_json::Value =
                    serde_json::from_str(call.body.as_deref().unwrap_or("{}"))
                        .map_err(|_| "d1 create body was not JSON".to_string())?;
                let name = body
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".to_string();
                self.databases.push((name, id.clone()));
                return Ok(serde_json::json!({
                    "success": true,
                    "result": { "uuid": id, "name": body["name"] }
                }));
            }
            if call.method == "DELETE" && call.path.contains("/d1/database/") {
                let id = call.path.rsplit('/').next().unwrap_or("");
                let before = self.databases.len();
                self.databases.retain(|(_, existing)| existing != id);
                if self.databases.len() == before {
                    return Ok(
                        serde_json::json!({ "success": false, "errors": [{ "code": 7404 }] }),
                    );
                }
                return Ok(serde_json::json!({ "success": true, "result": {} }));
            }
            let script = call
                .path
                .split("/workers/scripts/")
                .nth(1)
                .unwrap_or("")
                .split('/')
                .next()
                .unwrap_or("");
            if call.path.ends_with("/settings") {
                if !self.workers.iter().any(|name| name == script) {
                    return Ok(
                        serde_json::json!({ "success": false, "errors": [{ "code": 10007 }] }),
                    );
                }
                let database_id = self
                    .databases
                    .first()
                    .map(|(_, id)| id.as_str())
                    .unwrap_or("");
                let mut bindings = vec![serde_json::json!({
                    "type": "d1",
                    "name": "DB",
                    "id": database_id
                })];
                if self.hosted {
                    bindings.push(serde_json::json!({
                        "type": "plain_text",
                        "name": "HOSTED_INSTANCE",
                        "text": "true"
                    }));
                }
                bindings.push(serde_json::json!({
                    "type": "plain_text",
                    "name": "WATCHDOG_ENABLED",
                    "text": if self.watchdog_enabled { "true" } else { "false" }
                }));
                bindings.push(serde_json::json!({
                    "type": "plain_text",
                    "name": "ALERTS_ENABLED",
                    "text": "false"
                }));
                if let Some((_, id)) = self.namespaces.first() {
                    bindings.push(serde_json::json!({
                        "type": "durable_object_namespace",
                        "name": "MARMOT_SENDER",
                        "class_name": "MarmotSender",
                        "namespace_id": id
                    }));
                }
                return Ok(
                    serde_json::json!({ "success": true, "result": { "bindings": bindings } }),
                );
            }
            if call.method == "GET" && call.path.contains("/workers/scripts/") {
                if self.workers.iter().any(|name| name == script) {
                    return Ok(serde_json::json!({ "success": true, "result": { "id": script } }));
                }
                return Ok(serde_json::json!({ "success": false, "errors": [{ "code": 10007 }] }));
            }
            if call.method == "DELETE" && call.path.contains("/workers/scripts/") {
                if self.fail_worker_delete {
                    return Err("worker delete failed".into());
                }
                self.workers.retain(|name| name != script);
                self.namespaces.clear();
                return Ok(serde_json::json!({ "success": true, "result": {} }));
            }
            Err(format!("unexpected call {} {}", call.method, call.path))
        }
    }

    #[test]
    fn offboarding_deletes_the_recorded_customer_stack() {
        let plan = plan_provision("ada", "Ada").unwrap();
        let document = catalog(&plan, "http", "");
        let offboard = plan_offboard(&plan, &document).unwrap();
        let mut ledger = HostedLedger::default();
        let record = ledger.execute(&plan).unwrap();
        assert!(record.applied);
        let export = paused_export("ada");
        let foreign = paused_export("bea");
        let rejected = execute_offboard(
            &offboard,
            &record,
            &mut ledger.account,
            true,
            &foreign,
            &["0001_init"],
        )
        .unwrap_err();
        assert!(rejected.contains("different customer"), "{rejected}");
        assert_eq!(ledger.account.resource_count(), 3);
        assert_eq!(ledger.account.deletes, 0);
        let done = execute_offboard(
            &offboard,
            &record,
            &mut ledger.account,
            true,
            &export,
            &["0001_init"],
        )
        .unwrap();
        assert!(done.executed);
        assert!(done.export_retained);
        assert_eq!(done.retention_days, 14);
        assert_eq!(ledger.account.resource_count(), 0);
        assert_eq!(ledger.account.deletes, 3);
        let repeated = execute_offboard(
            &done,
            &record,
            &mut ledger.account,
            true,
            &export,
            &["0001_init"],
        )
        .unwrap_err();
        assert!(repeated.contains("already ran"), "{repeated}");
    }

    fn paused_export(customer: &str) -> String {
        crate::operational_backup::seal_operational_backup(
            crate::operational_backup::OperationalBackupInput {
                customer_id: customer.to_string(),
                created_at: 1,
                schema: vec!["0001_init".to_string()],
                tables: vec![crate::operational_backup::OperationalTable {
                    name: "monitor_state".to_string(),
                    columns: vec!["monitor_id".to_string()],
                    rows: Vec::new(),
                }],
            },
        )
        .unwrap()
    }
}
