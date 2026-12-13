//! Dry-run plans for a dedicated hosted instance.
//!
//! Nothing here creates a Worker, a D1 database, a Marmot namespace, or a
//! secret. A plan names resources and issued credential ids. Applying it, or
//! deleting them, is refused. A Marmot conversation is not portable, and a
//! stale cryptographic snapshot is not restored.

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
    let issued: Vec<&str> = plan
        .credentials
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    validate_catalog(
        document,
        Runtime::Cloudflare,
        CatalogTrust::Hosted { issued: &issued },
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

const BACKUP_KEYS: &[&str] = &["catalog", "checkHistoryCount", "schema", "excluded"];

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
    })
}

pub fn execute_offboard(plan: &OffboardPlan) -> Result<(), String> {
    let _ = plan;
    Err("dry run does not delete Cloudflare resources".into())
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
            error.contains("HTTP contract") || error.contains("probe"),
            "{error}"
        );
        let mistyped = document.replace(&probe.id, enable);
        let error = validate_customer_catalog(&plan, &mistyped).unwrap_err();
        assert!(error.contains("probe"), "{error}");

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
        assert!(execute_offboard(&offboard)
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
}
