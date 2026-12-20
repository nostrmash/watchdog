//! The operator catalog layer.
//!
//! A stored layer is merged onto the file or built-in catalog. It does not
//! replace those monitors. Environment and file configuration stay the
//! advanced path. The layer names credential ids and public URLs; it never
//! contains a secret.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::catalog::Runtime;
use crate::domain::{
    BlossomSpec, ChainCheckSpec, CheckKind, DnsCheckSpec, DnsRecordType, ElectrumSpec, EsploraSpec,
    HttpCheckSpec, JsonPredicate, LightningSpec, MonitorDefinition, NetCheckSpec, NostrRelaySpec,
    ProjectDefinition, Severity, TcpCheckSpec, TlsCheckSpec, VendorId,
};
use crate::url_policy::{assert_operator_url, operator_host_is_name};

const LAYER: &str = "operator";

/// Who is configuring a monitor URL.
///
/// A trusted operator owns the process and may watch a public HTTPS hostname.
/// A hosted customer stays on the restricted target rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorTrust {
    Trusted,
    Hosted,
}

/// Cloudflare fetches a hostname without pinning the address it resolves to.
/// Checking the URL string does not prevent DNS rebinding. The native process
/// still resolves the name and connects to those addresses.
pub const CLOUDFLARE_DNS_LIMIT: &str = "Cloudflare fetches a hostname without pinning the address it resolves to. Checking the URL string does not prevent DNS rebinding. The native process still resolves the name and connects to those addresses.";

/// What an authenticated Marmot authority said about the recipient.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthorityObservation {
    pub join: &'static str,
    pub recipient_token_ready: bool,
    pub binding: &'static str,
    pub canonical_membership: bool,
    /// `group`, `direct`, or `unknown`. A missing mode is not a group.
    pub authority_mode: &'static str,
}

/// The operator must send this exact acknowledgement to enable monitoring
/// before a test alert has been accepted. The page shows a warning first.
pub const ENABLE_WITHOUT_ACCEPTED_TEST: &str = "enable-without-accepted-test";

fn unseen(binding: &'static str) -> AuthorityObservation {
    AuthorityObservation {
        join: "not_observed",
        recipient_token_ready: false,
        binding,
        canonical_membership: false,
        authority_mode: "unknown",
    }
}

/// Whether a stored catalog document is the operator layer rather than a
/// full self-hosted catalog.
pub fn is_operator_layer(raw: &str) -> bool {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|value| {
            value
                .get("layer")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .as_deref()
        == Some(LAYER)
}

/// An empty layer. Publishing it changes nothing about the base catalog.
pub fn blank_layer() -> String {
    layer_text(&Layer::default())
}

/// A credential the operator may reference. The secret stays out of this view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownCredential {
    pub id: String,
    pub project_id: String,
    pub purpose: String,
    pub usable: bool,
}

/// Base catalog ids the layer may pause or remove without copying them.
#[derive(Clone, Debug)]
pub struct BaseIndex {
    pub projects: BTreeSet<String>,
    pub monitors: BTreeMap<String, String>,
}

/// Merged catalog plus the values that must overlay environment bindings.
#[derive(Clone, Debug)]
pub struct MergedCatalog {
    pub projects: Vec<ProjectDefinition>,
    pub monitors: Vec<MonitorDefinition>,
    pub overlay: BTreeMap<String, String>,
}

pub fn validate_layer(raw: &str, runtime: Runtime) -> Result<(), String> {
    validate_layer_for(raw, runtime, OperatorTrust::Trusted)
}

pub fn validate_layer_for(raw: &str, runtime: Runtime, trust: OperatorTrust) -> Result<(), String> {
    let layer = parse(raw)?;
    check_layer(&layer, runtime, &[], trust)
}

pub fn create_project(
    raw: &str,
    id: &str,
    name: &str,
    base: &BaseIndex,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    if !id_ok(id) || !name_ok(name) {
        return Err("project is invalid".into());
    }
    if let Some(project) = layer.projects.iter().find(|project| project.id == id) {
        if project.name == name {
            return finish(layer, runtime, trust);
        }
        return Err("project already exists".into());
    }
    if base.projects.contains(id) {
        return Err("project already exists".into());
    }
    layer.projects.push(LayerProject {
        id: id.to_string(),
        name: name.to_string(),
        sender_credential: String::new(),
    });
    finish(layer, runtime, trust)
}

pub fn set_project_sender(
    raw: &str,
    project_id: &str,
    credential_id: &str,
    known: &[KnownCredential],
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    {
        let project = layer
            .projects
            .iter_mut()
            .find(|project| project.id == project_id)
            .ok_or_else(|| "project is missing".to_string())?;
        if project.sender_credential == credential_id {
            return finish(layer, runtime, trust);
        }
        require_credential(known, credential_id, project_id, "nostr_sender")?;
        project.sender_credential = credential_id.to_string();
    }
    layer.trials.remove(project_id);
    finish(layer, runtime, trust)
}

pub fn add_monitor(
    raw: &str,
    draft: MonitorDraft<'_>,
    base: &BaseIndex,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    if let Some(existing) = layer.monitors.iter().find(|monitor| monitor.id == draft.id) {
        if existing.project == draft.project
            && existing.name == draft.name
            && existing.url == draft.url
            && existing.predicate == draft.predicate
            && existing.predicate_equals == draft.predicate_equals
            && existing.interval_seconds == draft.interval_seconds
            && existing.failure_threshold == draft.failure_threshold
            && existing.recovery_threshold == draft.recovery_threshold
            && existing.thresholds_set == draft.thresholds_set
            && existing.kind == draft.kind
            && existing.address == draft.address
            && existing.probe_credential == draft.probe_credential
            && existing.sha256 == draft.sha256
        {
            return finish(layer, runtime, trust);
        }
        return Err("monitor already exists".into());
    }
    if base.monitors.contains_key(draft.id) {
        return Err("monitor already exists".into());
    }
    let monitor = draft.into_monitor(runtime, trust)?;
    if !layer
        .projects
        .iter()
        .any(|project| project.id == monitor.project)
        && !base.projects.contains(&monitor.project)
    {
        return Err("project is missing".into());
    }
    // A new monitor stays paused. Resume is the step that starts ordinary alerts.
    layer.paused.push(monitor.id.clone());
    layer.bindings.insert(on_key(&monitor.id), "false".into());
    write_target_bindings(&mut layer, &monitor);
    layer.monitors.push(monitor);
    check_layer(&layer, runtime, &[], trust)?;
    finish(layer, runtime, trust)
}

pub fn edit_monitor(
    raw: &str,
    draft: MonitorDraft<'_>,
    base: &BaseIndex,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    let was_paused = layer.paused.iter().any(|id| id == draft.id);
    let previous_on = layer.bindings.get(&on_key(draft.id)).cloned();
    let previous = layer
        .monitors
        .iter()
        .find(|row| row.id == draft.id)
        .cloned();
    let mut monitor = draft.into_monitor(runtime, trust)?;
    if let Some(previous) = previous {
        if monitor.probe_credential.is_empty() {
            monitor.probe_credential = previous.probe_credential;
        }
        if monitor.sha256.is_empty() {
            monitor.sha256 = previous.sha256;
        }
        if monitor.routing_profile.is_empty() {
            monitor.routing_profile = previous.routing_profile;
        }
        if monitor.hub_name.is_empty() {
            monitor.hub_name = previous.hub_name;
        }
        if monitor.hub_region.is_empty() {
            monitor.hub_region = previous.hub_region;
        }
    }
    if !base.monitors.contains_key(&monitor.id)
        && !layer.monitors.iter().any(|row| row.id == monitor.id)
    {
        return Err("monitor is missing".into());
    }
    if !layer
        .projects
        .iter()
        .any(|project| project.id == monitor.project)
        && !base.projects.contains(&monitor.project)
    {
        return Err("project is missing".into());
    }
    layer.monitors.retain(|row| row.id != monitor.id);
    let enabled = if was_paused {
        "false"
    } else {
        previous_on.as_deref().unwrap_or("false")
    };
    layer
        .bindings
        .insert(on_key(&monitor.id), enabled.to_string());
    write_target_bindings(&mut layer, &monitor);
    layer.removed_monitors.retain(|id| id != &monitor.id);
    layer.monitors.push(monitor);
    check_layer(&layer, runtime, &[], trust)?;
    finish(layer, runtime, trust)
}

pub fn pause_monitor(
    raw: &str,
    id: &str,
    base: &BaseIndex,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    if !known_monitor(&layer, base, id) {
        return Err("monitor is missing".into());
    }
    if !layer.paused.iter().any(|paused| paused == id) {
        layer.paused.push(id.to_string());
    }
    if let Some(enable) = base.monitors.get(id) {
        layer.bindings.insert(enable.clone(), "false".into());
    }
    layer.bindings.insert(on_key(id), "false".into());
    finish(layer, runtime, trust)
}

pub fn resume_monitor(
    raw: &str,
    id: &str,
    base: &BaseIndex,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    if !known_monitor(&layer, base, id) {
        return Err("monitor is missing".into());
    }
    layer.paused.retain(|paused| paused != id);
    if let Some(enable) = base.monitors.get(id) {
        layer.bindings.insert(enable.clone(), "true".into());
    }
    layer.bindings.insert(on_key(id), "true".into());
    finish(layer, runtime, trust)
}

pub fn remove_monitor(
    raw: &str,
    id: &str,
    base: &BaseIndex,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    if !known_monitor(&layer, base, id) {
        return Err("monitor is missing".into());
    }
    layer.monitors.retain(|monitor| monitor.id != id);
    layer.paused.retain(|paused| paused != id);
    if !layer.removed_monitors.iter().any(|removed| removed == id) {
        layer.removed_monitors.push(id.to_string());
    }
    layer.bindings.insert(on_key(id), "false".into());
    finish(layer, runtime, trust)
}

pub fn rename_project(
    raw: &str,
    id: &str,
    name: &str,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    if !name_ok(name) {
        return Err("project is invalid".into());
    }
    let project = layer
        .projects
        .iter_mut()
        .find(|project| project.id == id)
        .ok_or_else(|| "project is missing".to_string())?;
    project.name = name.to_string();
    finish(layer, runtime, trust)
}

pub fn remove_project(
    raw: &str,
    id: &str,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    if layer.monitors.iter().any(|monitor| monitor.project == id) {
        return Err("project has monitors".into());
    }
    let before = layer.projects.len();
    layer.projects.retain(|project| project.id != id);
    if layer.projects.len() == before {
        return Err("project is missing".into());
    }
    layer.routes.remove(id);
    finish(layer, runtime, trust)
}

/// `None` leaves a switch alone. `true` removes the page override so the
/// environment decides. `false` records an off switch. The caller rejects a
/// request to turn on a switch the environment has forced off.
pub fn set_switches(
    raw: &str,
    checks: Option<bool>,
    alerts: Option<bool>,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    apply_switch(&mut layer, "WATCHDOG_ENABLED", checks);
    apply_switch(&mut layer, "ALERTS_ENABLED", alerts);
    finish(layer, runtime, trust)
}

fn apply_switch(layer: &mut Layer, key: &str, value: Option<bool>) {
    let Some(value) = value else {
        return;
    };
    if value {
        layer.bindings.remove(key);
    } else {
        layer.bindings.insert(key.to_string(), "false".into());
    }
}

pub fn installation_view(
    env_checks: bool,
    env_alerts: bool,
    raw: &str,
    runtime: &str,
    get: &impl Fn(&str) -> String,
) -> Value {
    let layer = parse(raw).unwrap_or_default();
    let page_off = |key: &str| {
        layer
            .bindings
            .get(key)
            .is_some_and(|value| value == "false")
    };
    let checks_off = page_off("WATCHDOG_ENABLED");
    let alerts_off = page_off("ALERTS_ENABLED");
    let version = {
        let id = crate::settings::build_id(&get("WATCHDOG_BUILD_ID"));
        if id.is_empty() {
            "unspecified".to_string()
        } else {
            id
        }
    };
    let shown = |name: &str, secret: bool| {
        let env = get(name);
        let page = layer.bindings.get(name).cloned().unwrap_or_default();
        let source = if !page.is_empty() {
            "page"
        } else if !env.is_empty() {
            "environment"
        } else {
            "default"
        };
        let value = if secret {
            if env.is_empty() && page.is_empty() {
                "not set".to_string()
            } else {
                "set".to_string()
            }
        } else if !page.is_empty() {
            page
        } else if !env.is_empty() {
            env
        } else {
            "default".to_string()
        };
        json!({"name": name, "value": value, "source": source})
    };
    json!({
        "checks": {
            "environment": env_checks,
            "page": !checks_off,
            "effective": env_checks && !checks_off,
        },
        "alerts": {
            "environment": env_alerts,
            "page": !alerts_off,
            "effective": env_alerts && !alerts_off,
        },
        "hosted": false,
        "runtime": runtime,
        "version": version,
        "retention": {
            "failedAlertDays": 30,
            "closedIncidentDays": 90,
        },
        "settings": [
            shown("WATCHDOG_ENABLED", false),
            shown("ALERTS_ENABLED", false),
            shown("CHECK_TIMEOUT_MS", false),
            shown("CHECK_HISTORY", false),
            shown("DASHBOARD_ENABLED", false),
            shown("PUBLIC_STATUS_PAGE", false),
            shown("HEARTBEAT_STALE_SECONDS", false),
            shown("OPERATOR_TOKEN", true),
            shown("STATUS_READ_TOKEN", true),
            shown("CATALOG_SEAL_KEY", true),
        ],
    })
}

fn optional_bool(body: &Value, key: &str) -> Option<bool> {
    body.get(key).and_then(Value::as_bool)
}

pub fn set_route(
    raw: &str,
    project_id: &str,
    route: RouteDraft<'_>,
    base: &BaseIndex,
    known: &[KnownCredential],
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    let mut layer = parse(raw)?;
    if !layer
        .projects
        .iter()
        .any(|project| project.id == project_id)
        && !base.projects.contains(project_id)
    {
        return Err("project is missing".into());
    }
    let stored = route.into_route(project_id, known, runtime, trust)?;
    let previous = layer.routes.get(project_id).cloned();
    if previous.as_ref().is_some_and(|old| {
        old.recipient != stored.recipient
            || old.conversation != stored.conversation
            || old.group_name != stored.group_name
    }) {
        layer.trials.remove(project_id);
    }
    layer.routes.insert(project_id.to_string(), stored);
    check_layer(&layer, runtime, known, trust)?;
    finish(layer, runtime, trust)
}

/// Records which sender, recipient, and conversation a test alert belongs to.
/// A later change of any of those drops the record inside the edit itself.
pub fn bind_test(
    raw: &str,
    project_id: &str,
    alert_id: &str,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    if !alert_id_ok(alert_id) || !id_ok(project_id) {
        return Err("test alert is invalid".into());
    }
    let mut layer = parse(raw)?;
    let sender = layer
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .map(|project| project.sender_credential.clone())
        .ok_or_else(|| "project is missing".to_string())?;
    if sender.is_empty() {
        return Err("sender is missing".into());
    }
    let route = layer
        .routes
        .get(project_id)
        .ok_or_else(|| "recipient is missing".to_string())?;
    if route.recipient.is_empty() {
        return Err("recipient is missing".into());
    }
    let trial = SetupTrial {
        sender_credential: sender,
        recipient: route.recipient.clone(),
        conversation: if route.conversation == "group" {
            "group".to_string()
        } else {
            "direct".to_string()
        },
        alert_id: alert_id.to_string(),
    };
    if layer.trials.get(project_id) == Some(&trial) {
        return finish(layer, runtime, trust);
    }
    layer.trials.insert(project_id.to_string(), trial);
    finish(layer, runtime, trust)
}

/// Merge a layer onto a base catalog. The base lists are not mutated.
pub fn merge(
    base_projects: Vec<ProjectDefinition>,
    base_monitors: Vec<MonitorDefinition>,
    raw: &str,
    runtime: Runtime,
) -> Result<MergedCatalog, String> {
    let layer = parse(raw)?;
    check_layer(&layer, runtime, &[], OperatorTrust::Trusted)?;
    let mut projects = base_projects;
    for project in &layer.projects {
        projects.retain(|row| row.id.as_ref() != project.id);
        projects.push(ProjectDefinition {
            id: project.id.clone().into(),
            display_name: project.name.clone().into(),
            contact_name: project.name.clone().into(),
            sender_secret: if project.sender_credential.is_empty() {
                format!("OPERATOR_SENDER_{}", binding_suffix(&project.id)).into()
            } else {
                project.sender_credential.clone().into()
            },
        });
    }
    let removed: BTreeSet<&str> = layer.removed_monitors.iter().map(String::as_str).collect();
    let mut monitors: Vec<MonitorDefinition> = base_monitors
        .into_iter()
        .filter(|monitor| !removed.contains(monitor.id.as_ref()))
        .filter(|monitor| {
            !layer
                .monitors
                .iter()
                .any(|row| row.id == monitor.id.as_ref())
        })
        .collect();
    for monitor in &layer.monitors {
        if removed.contains(monitor.id.as_str()) {
            continue;
        }
        monitors.push(monitor.definition());
    }
    let mut overlay = layer.bindings.clone();
    for id in &layer.paused {
        if let Some(monitor) = monitors.iter().find(|monitor| monitor.id.as_ref() == id) {
            overlay.insert(monitor.enable_var.to_string(), "false".into());
        }
    }
    overlay.extend(route_overlay(&layer));
    Ok(MergedCatalog {
        projects,
        monitors,
        overlay,
    })
}

/// Read a setting. Overlay wins for ordinary keys. Map settings are merged
/// so an operator route does not erase environment routes. A credential id
/// resolves to the opened secret.
pub fn resolve_setting(
    key: &str,
    env: &impl Fn(&str) -> String,
    overlay: &BTreeMap<String, String>,
    credentials: &HashMap<String, String>,
) -> String {
    // The process owns trust, identity, limits, admin authorization, and the
    // outbound policy. A catalog overlay or an opened credential cannot replace
    // them.
    if crate::trust::process_owned(key) {
        return env(key);
    }
    let from_env = env(key);
    let raw = if matches!(
        key,
        "PROJECT_RECIPIENTS" | "WEBHOOKS" | "TELEGRAM_CHAT_IDS" | "EMAIL_RECIPIENTS"
    ) {
        merge_maps(
            &from_env,
            overlay.get(key).map(String::as_str).unwrap_or(""),
        )
    } else {
        overlay.get(key).cloned().unwrap_or(from_env)
    };
    if crate::trust::url_setting(key) {
        if raw.contains("nsec1") {
            return String::new();
        }
        if let Some(secret) = credentials.get(key).or_else(|| credentials.get(&raw)) {
            if crate::trust::opened_url(secret) {
                return secret.clone();
            }
            return String::new();
        }
        return raw;
    }
    if let Some(secret) = credentials.get(key) {
        return secret.clone();
    }
    credentials.get(&raw).cloned().unwrap_or(raw)
}

/// Applies one operator edit to the current layer. A full catalog document is
/// left untouched: that path stays `POST /v1/catalog`.
pub fn apply_change(
    action: &str,
    current: &str,
    body: &Value,
    base: &BaseIndex,
    known: &[KnownCredential],
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<String, String> {
    if action == "import" {
        let document = body
            .get("document")
            .and_then(Value::as_str)
            .ok_or_else(|| "catalog layer is invalid".to_string())?;
        validate_layer_for(document, runtime, trust)?;
        return Ok(document.to_string());
    }
    let current = if current.trim().is_empty() {
        blank_layer()
    } else if is_operator_layer(current) {
        current.to_string()
    } else {
        return Err("catalog_managed_as_document".into());
    };
    match action {
        "project" => create_project(
            &current,
            field(body, "id")?,
            field(body, "name")?,
            base,
            runtime,
            trust,
        ),
        "monitor" | "monitor-edit" => {
            let draft = monitor_draft(body)?;
            if action == "monitor" {
                add_monitor(&current, draft, base, runtime, trust)
            } else {
                edit_monitor(&current, draft, base, runtime, trust)
            }
        }
        "pause" => pause_monitor(&current, field(body, "id")?, base, runtime, trust),
        "resume" => resume_monitor(&current, field(body, "id")?, base, runtime, trust),
        "remove" => remove_monitor(&current, field(body, "id")?, base, runtime, trust),
        "rename-project" => rename_project(
            &current,
            field(body, "id")?,
            field(body, "name")?,
            runtime,
            trust,
        ),
        "remove-project" => remove_project(&current, field(body, "id")?, runtime, trust),
        "settings" => set_switches(
            &current,
            optional_bool(body, "checks"),
            optional_bool(body, "alerts"),
            runtime,
            trust,
        ),
        "bind-test" => bind_test(
            &current,
            field(body, "project")?,
            field(body, "alertId")?,
            runtime,
            trust,
        ),
        "route" => {
            let recipients = string_list(body, "emailRecipients")?;
            set_route(
                &current,
                field(body, "project")?,
                RouteDraft {
                    recipient: field(body, "recipient").unwrap_or(""),
                    conversation: field(body, "conversation").unwrap_or(""),
                    group_name: field(body, "groupName").unwrap_or(""),
                    webhook_url: field(body, "webhookUrl").unwrap_or(""),
                    email_credential: field(body, "emailCredential").unwrap_or(""),
                    email_recipients: &recipients,
                    telegram_credential: field(body, "telegramCredential").unwrap_or(""),
                    telegram_chat: field(body, "telegramChat").unwrap_or(""),
                },
                base,
                known,
                runtime,
                trust,
            )
        }
        _ => Err("unknown operator action".into()),
    }
}

/// The project that owns an operator-layer monitor, when this id is one.
pub fn operator_monitor_project(raw: &str, monitor_id: &str) -> Option<String> {
    let layer = parse(raw).ok()?;
    layer
        .monitors
        .iter()
        .find(|monitor| monitor.id == monitor_id)
        .map(|monitor| monitor.project.clone())
}

fn alert_id_ok(id: &str) -> bool {
    id.starts_with("alt_") && operation_id_ok(id)
}

pub fn operation_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':'))
}

/// Maps an authority payload to a join word. A payload that is not
/// authenticated is `not_observed`, which is neither joined nor not joined.
pub fn observe_authority(evidence: &Value) -> AuthorityObservation {
    let binding = evidence
        .get("binding")
        .and_then(Value::as_str)
        .unwrap_or("not_observed");
    if binding != "authenticated" {
        return unseen(match binding {
            "unauthorized" => "unauthorized",
            "unavailable" => "unavailable",
            "identity_mismatch" => "identity_mismatch",
            "helper_unconfigured" => "helper_unconfigured",
            "helper_unavailable" => "helper_unavailable",
            _ => "not_observed",
        });
    }
    let tokens = evidence.get("recipientTokenReady") == Some(&Value::Bool(true));
    let mode = authority_mode(evidence);
    if invitation_cancelled(evidence) {
        return AuthorityObservation {
            join: "invitation_cancelled",
            recipient_token_ready: tokens,
            binding: "authenticated",
            canonical_membership: evidence.get("canonicalMembership") == Some(&Value::Bool(true)),
            authority_mode: mode,
        };
    }
    let ready = evidence.get("conversationReady") == Some(&Value::Bool(true));
    let welcome = evidence.get("welcomeAccepted") == Some(&Value::Bool(true));
    let join = if ready && tokens {
        "joined"
    } else if ready {
        "tokens_missing"
    } else if welcome {
        "invited"
    } else {
        "not_joined"
    };
    AuthorityObservation {
        join,
        recipient_token_ready: tokens,
        binding: "authenticated",
        canonical_membership: evidence.get("canonicalMembership") == Some(&Value::Bool(true)),
        authority_mode: mode,
    }
}

fn authority_mode(evidence: &Value) -> &'static str {
    match evidence
        .get("configuredConversationMode")
        .and_then(Value::as_str)
        .or_else(|| {
            evidence
                .get("activeConversationMode")
                .and_then(Value::as_str)
        }) {
        Some("group") => "group",
        Some("direct") => "direct",
        _ => "unknown",
    }
}

/// A saved group name is not a conversation. Group mode is established only
/// when the authority reports canonical membership for a group. Direct mode
/// is established when that same authority has a direct conversation.
pub fn conversation_place(mode: &str, observation: &AuthorityObservation) -> &'static str {
    if observation.binding != "authenticated" {
        return "not_observed";
    }
    if observation.join == "invitation_cancelled" {
        return "cancelled";
    }
    if mode == "group" {
        if observation.canonical_membership && observation.authority_mode == "group" {
            "established"
        } else {
            "local_only"
        }
    } else if observation.authority_mode == "group" {
        "not_established"
    } else if matches!(observation.join, "joined" | "tokens_missing" | "invited") {
        "established"
    } else {
        "not_established"
    }
}

fn invitation_cancelled(evidence: &Value) -> bool {
    evidence.get("invitationCancelled") == Some(&Value::Bool(true))
        || evidence
            .pointer("/pendingMigration/migrationStatus")
            .and_then(Value::as_str)
            == Some("cancelled")
        || evidence
            .pointer("/pendingMigration/phase")
            .and_then(Value::as_str)
            == Some("cancelled")
}

/// Normalizes a native helper readiness payload. Cloudflare evidence that
/// already says `binding: authenticated` is kept. Anything else is not an
/// observation that the recipient joined.
pub fn evidence_from_helper(value: &Value) -> Value {
    match value.get("binding").and_then(Value::as_str) {
        Some("authenticated") => return value.clone(),
        Some(binding) => return json!({"binding": binding}),
        None => {}
    }
    if value.get("error").is_some() || value.get("conversationReady").is_none() {
        return json!({"binding": "not_observed"});
    }
    let tokens = value
        .get("activeRecipientTokens")
        .and_then(Value::as_u64)
        .is_some_and(|count| count > 0)
        || value.get("recipientTokenReady") == Some(&Value::Bool(true));
    json!({
        "binding": "authenticated",
        "conversationReady": value.get("conversationReady").cloned().unwrap_or(Value::Bool(false)),
        "canonicalMembership": value.get("canonicalMembership").cloned().unwrap_or(Value::Bool(false)),
        "configuredConversationMode": value.get("configuredConversationMode").cloned().unwrap_or(Value::Null),
        "activeConversationMode": value.get("activeConversationMode").cloned().unwrap_or(Value::Null),
        "recipientTokenReady": tokens,
        "welcomeAccepted": value.get("welcomeAccepted").cloned().unwrap_or(Value::Bool(false)),
        "invitationCancelled": invitation_cancelled(value),
        "pendingMigration": value.get("pendingMigration").cloned().unwrap_or(Value::Null),
    })
}

/// Ordinary checks may run only after the recipient has joined and a push
/// token is ready. A cancelled invitation, a missing token, or an authority
/// that was not read does not qualify. A failed test alert is not an input.
pub fn ordinary_alerts_ready(status: &Value) -> bool {
    status.get("project") == Some(&Value::Bool(true))
        && status.get("check") == Some(&Value::Bool(true))
        && status.get("sender") == Some(&Value::Bool(true))
        && status.get("recipient") == Some(&Value::Bool(true))
        && status.get("join").and_then(Value::as_str) == Some("joined")
        && status.get("recipientTokenReady") == Some(&Value::Bool(true))
}

/// Whether one stored outbox row is the setup test for this project.
pub fn counts_as_setup_test(
    project: &str,
    project_id: &str,
    monitor_id: &str,
    destination: &str,
    class: &str,
) -> bool {
    project_id == project
        && monitor_id == format!("test-{project}")
        && destination == "marmot"
        && class == "test"
}

/// A relay or push phase, as a word the setup page can show.
pub fn acceptance_word(specific: Option<&str>, overall: &str) -> &'static str {
    if matches!(
        specific,
        Some(
            "relay_accepted"
                | "push_trigger_accepted"
                | "accepted"
                | "message_accepted"
                | "published"
        )
    ) {
        return "accepted";
    }
    // Native Marmot settles relay-accepted messages with an unobservable push
    // trigger once delivery accepts permanent push uncertainty.
    if matches!(specific, Some("unobservable" | "push_unobservable")) && overall == "relay_accepted"
    {
        return "accepted";
    }
    if overall == "failed" || matches!(specific, Some("failed" | "terminal_failure" | "rejected")) {
        return "failed";
    }
    if specific.is_some_and(|value| !value.is_empty())
        || matches!(overall, "queued" | "retrying" | "relay_accepted")
    {
        return "waiting";
    }
    "not_sent"
}

fn push_test_acceptance_word(
    message_state: Option<&str>,
    push_state: Option<&str>,
    overall: &str,
) -> &'static str {
    let message_ready = matches!(
        message_state,
        Some(
            "relay_accepted"
                | "push_trigger_accepted"
                | "accepted"
                | "message_accepted"
                | "published"
        )
    );
    if message_ready && matches!(push_state, Some("unobservable" | "push_unobservable")) {
        return "accepted";
    }
    acceptance_word(push_state, overall)
}

/// Adds the test-alert words. Phone delivery is never inferred from them.
pub fn with_test_evidence(
    status: &mut Value,
    message_state: Option<&str>,
    push_state: Option<&str>,
    overall: &str,
) {
    let bound = status
        .get("testAlertId")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    let (relay, push) = if bound {
        (
            acceptance_word(message_state, overall),
            push_test_acceptance_word(message_state, push_state, overall),
        )
    } else {
        ("not_sent", "not_sent")
    };
    if let Some(object) = status.as_object_mut() {
        object.insert(
            "test".into(),
            json!({
                "relay": relay,
                "push": push,
                "phone": "not_observed",
            }),
        );
    }
}

fn trial_matches(status: &Value) -> bool {
    let sender = status
        .get("senderCredential")
        .and_then(Value::as_str)
        .unwrap_or("");
    let recipient = status
        .get("recipientKey")
        .and_then(Value::as_str)
        .unwrap_or("");
    let conversation = status
        .get("conversation")
        .and_then(Value::as_str)
        .unwrap_or("");
    let alert = status
        .get("testAlertId")
        .and_then(Value::as_str)
        .unwrap_or("");
    !sender.is_empty()
        && !recipient.is_empty()
        && !alert.is_empty()
        && status.get("trialSender").and_then(Value::as_str) == Some(sender)
        && status.get("trialRecipient").and_then(Value::as_str) == Some(recipient)
        && status.get("trialConversation").and_then(Value::as_str) == Some(conversation)
}

/// Monitoring stays paused until the authority conversation is established,
/// the recipient has joined, a push token is ready, and the bound test alert
/// was accepted by a relay and a push trigger. The override phrase skips only
/// the test. It does not skip the authority, the join, or the push token.
pub fn release_decision(
    status: &Value,
    message_state: Option<&str>,
    push_state: Option<&str>,
    overall: &str,
    override_ack: Option<&str>,
) -> Result<&'static str, &'static str> {
    if !ordinary_alerts_ready(status)
        || status.get("conversationAuthority").and_then(Value::as_str) != Some("established")
    {
        return Err(if ordinary_alerts_ready(status) {
            "conversation_not_established"
        } else {
            "alerts_not_ready"
        });
    }
    let accepted = trial_matches(status)
        && acceptance_word(message_state, overall) == "accepted"
        && push_test_acceptance_word(message_state, push_state, overall) == "accepted";
    if accepted {
        return Ok("accepted-test");
    }
    if override_ack == Some(ENABLE_WITHOUT_ACCEPTED_TEST) {
        return Ok("override");
    }
    Err("test_not_accepted")
}

fn monitor_draft(body: &Value) -> Result<MonitorDraft<'_>, String> {
    Ok(MonitorDraft {
        id: field(body, "id")?,
        project: field(body, "project")?,
        name: field(body, "name")?,
        url: field(body, "url")?,
        predicate: field(body, "predicate").unwrap_or(""),
        predicate_equals: field(body, "predicateEquals").unwrap_or(""),
        interval_seconds: optional_i64(body, "intervalSeconds", 60)?,
        failure_threshold: optional_i64(body, "failureThreshold", 2)?,
        recovery_threshold: optional_i64(body, "recoveryThreshold", 2)?,
        thresholds_set: body.get("thresholdsSet") == Some(&Value::Bool(true)),
        kind: text_or(body, "kind", "http"),
        address: text_or(body, "address", ""),
        record_type: text_or(body, "recordType", "A"),
        expected: text_or(body, "expected", ""),
        warn_days: optional_i64(body, "warnDays", 14)?,
        body_contains: text_or(body, "bodyContains", ""),
        max_latency_ms: optional_i64(body, "maxLatencyMs", 0)?,
        expected_status: optional_i64(body, "expectedStatus", 200)?,
        severity: text_or(body, "severity", "critical"),
        public: body.get("public").and_then(Value::as_bool).unwrap_or(false),
        probe_credential: text_or(body, "probeCredential", ""),
        sha256: text_or(body, "sha256", ""),
        routing_profile: text_or(body, "routingProfile", ""),
        hub_name: text_or(body, "hubName", ""),
        hub_region: text_or(body, "hubRegion", ""),
    })
}

/// Builds the monitor a try-once check will run. The draft is validated the
/// same way a saved monitor is, and nothing is written.
pub fn draft_definition(
    body: &Value,
    runtime: Runtime,
    trust: OperatorTrust,
) -> Result<MonitorDefinition, String> {
    let draft = monitor_draft(body)?;
    Ok(draft.into_monitor(runtime, trust)?.definition())
}

/// Values a try-once check reads in place of the catalog overlay.
pub fn draft_lookup(body: &Value, key: &str) -> Option<String> {
    let id = body.get("id").and_then(Value::as_str).unwrap_or("");
    if id.is_empty() {
        return None;
    }
    let pairs = [
        (url_key(id), "url"),
        (addr_key(id), "address"),
        (secret_key(id), "secret"),
        (sha_key(id), "sha256"),
        (profile_key(id), "routingProfile"),
        (hub_key(id), "hubName"),
        (region_key(id), "hubRegion"),
    ];
    for (binding, field) in pairs {
        if key == binding {
            let value = body.get(field).and_then(Value::as_str).unwrap_or("");
            return Some(value.to_string());
        }
    }
    None
}

pub fn secret_key(id: &str) -> String {
    format!("OPERATOR_SECRET_{}", binding_suffix(id))
}

fn text_or<'a>(body: &'a Value, key: &str, default: &'a str) -> &'a str {
    body.get(key).and_then(Value::as_str).unwrap_or(default)
}

fn optional_i64(body: &Value, key: &str, default: i64) -> Result<i64, String> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(number)) => number.as_i64().ok_or_else(|| format!("{key} is invalid")),
        Some(_) => Err(format!("{key} is invalid")),
    }
}

fn field<'a>(body: &'a Value, key: &str) -> Result<&'a str, String> {
    match body.get(key) {
        None | Some(Value::Null) => Err(format!("{key} is invalid")),
        Some(Value::String(value)) => Ok(value.as_str()),
        Some(_) => Err(format!("{key} is invalid")),
    }
}

fn string_list(body: &Value, key: &str) -> Result<Vec<String>, String> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("{key} is invalid"))
            })
            .collect(),
        Some(_) => Err(format!("{key} is invalid")),
    }
}

pub fn onboarding(
    raw: &str,
    project_id: &str,
    known: &[KnownCredential],
    runtime: Runtime,
    observation: AuthorityObservation,
) -> Value {
    let layer = parse(raw).unwrap_or_default();
    let project = layer
        .projects
        .iter()
        .find(|project| project.id == project_id);
    let saved = layer
        .monitors
        .iter()
        .find(|monitor| monitor.project == project_id);
    let monitor = saved.is_some();
    let sender_credential = project
        .map(|project| project.sender_credential.as_str())
        .unwrap_or("");
    let sender = project.is_some_and(|project| {
        known.iter().any(|credential| {
            credential.usable
                && credential.purpose == "nostr_sender"
                && credential.id == project.sender_credential
        })
    });
    let route = layer.routes.get(project_id);
    let recipient_key = route.map(|route| route.recipient.as_str()).unwrap_or("");
    let recipient = !recipient_key.is_empty();
    let conversation = route
        .map(|route| {
            if route.conversation == "group" {
                "group"
            } else {
                "direct"
            }
        })
        .unwrap_or("direct");
    let trial = layer.trials.get(project_id);
    let paused = saved.is_none_or(|monitor| layer.paused.iter().any(|id| id == &monitor.id));
    let dns_pinning = if runtime == Runtime::Cloudflare {
        "unavailable"
    } else {
        "native"
    };
    let mut status = json!({
        "project": project.is_some(),
        "projectName": project.map(|project| project.name.as_str()).unwrap_or(""),
        "monitorId": saved.map(|monitor| monitor.id.as_str()).unwrap_or(""),
        "monitorName": saved.map(|monitor| monitor.name.as_str()).unwrap_or(""),
        "url": saved.map(|monitor| monitor.url.as_str()).unwrap_or(""),
        "target": monitor,
        "check": monitor,
        "thresholdsSet": saved.is_some_and(|monitor| monitor.thresholds_set),
        "intervalSeconds": saved.map(|monitor| monitor.interval_seconds).unwrap_or(60),
        "failureThreshold": saved.map(|monitor| monitor.failure_threshold).unwrap_or(2),
        "recoveryThreshold": saved.map(|monitor| monitor.recovery_threshold).unwrap_or(2),
        "sender": sender,
        "senderCredential": sender_credential,
        "recipient": recipient,
        "recipientKey": recipient_key,
        "groupName": route.map(|route| route.group_name.as_str()).unwrap_or(""),
        "conversation": conversation,
        "conversationAuthority": conversation_place(conversation, &observation),
        "join": observation.join,
        "recipientTokenReady": observation.recipient_token_ready,
        "authority": observation.binding,
        "paused": paused,
        "monitoring": if monitor && !paused { "enabled" } else { "paused" },
        "testAlertId": trial.map(|trial| trial.alert_id.as_str()).unwrap_or(""),
        "trialSender": trial.map(|trial| trial.sender_credential.as_str()).unwrap_or(""),
        "trialRecipient": trial.map(|trial| trial.recipient.as_str()).unwrap_or(""),
        "trialConversation": trial.map(|trial| trial.conversation.as_str()).unwrap_or(""),
        "notifications": if sender && recipient { "configured" } else { "incomplete" },
        "dnsPinning": dns_pinning,
    });
    let alerts = if ordinary_alerts_ready(&status) {
        "ready"
    } else {
        "paused"
    };
    if let Some(object) = status.as_object_mut() {
        object.insert("alerts".into(), json!(alerts));
    }
    let summary = readiness_summary(&status);
    if let Some(object) = status.as_object_mut() {
        object.insert("summary".into(), json!(summary));
        if runtime == Runtime::Cloudflare {
            object.insert("dnsLimit".into(), json!(CLOUDFLARE_DNS_LIMIT));
        }
    }
    status
}

fn fingerprint(value: &str) -> String {
    let text = value.trim();
    if text.is_empty() {
        return String::new();
    }
    if text.len() <= 12 {
        return "configured".into();
    }
    format!("{}…{}", &text[..6], &text[text.len() - 4..])
}

fn channel_enabled(
    settings: &crate::settings::Settings,
    get: &impl Fn(&str) -> String,
    project_id: &str,
    pick: impl Fn(&crate::settings::TransportRoute) -> bool,
) -> bool {
    use crate::domain::Severity;
    [Severity::Info, Severity::Warning, Severity::Critical]
        .into_iter()
        .any(|severity| {
            pick(&crate::settings::route_for(
                settings, get, project_id, severity,
            ))
        })
}

fn source_of(get: &impl Fn(&str) -> String, key: &str) -> &'static str {
    if get(key).is_empty() {
        "default"
    } else {
        "environment"
    }
}

/// Sanitized effective alert routes for one project. Catalog fields stay on
/// the onboarding document; this block says what delivery actually uses.
pub fn effective_alert_routes(
    get: &impl Fn(&str) -> String,
    project_id: &str,
    catalog_recipient: &str,
    catalog_sender: bool,
) -> Value {
    let settings = crate::settings::load_settings(get);
    let recipients = crate::catalog::project_recipient_values(
        &get("PROJECT_RECIPIENTS"),
        &get("ADMIN_NPUB"),
        project_id,
    )
    .unwrap_or_default();
    let env_recipient = recipients.first().cloned().unwrap_or_default();
    let catalog_set = !catalog_recipient.trim().is_empty();
    let runtime_set = !env_recipient.is_empty();
    let source = match (catalog_set, runtime_set) {
        (true, true) if catalog_recipient.trim() != env_recipient.trim() => "merged",
        (true, _) => "catalog",
        (false, true) => "environment",
        (false, false) => "none",
    };
    let sender_env = crate::catalog::projects()
        .into_iter()
        .find(|project| project.id == project_id)
        .is_some_and(|project| !get(&project.sender_secret).is_empty());
    json!({
        "recipient": {
            "configured": catalog_set || runtime_set,
            "source": source,
            "editable": source != "environment",
            "fingerprint": fingerprint(if catalog_set { catalog_recipient } else { &env_recipient }),
        },
        "sender": {
            "configured": catalog_sender || sender_env,
            "source": if catalog_sender { "catalog" } else if sender_env { "environment" } else { "none" },
        },
        "channels": {
            "marmot": {
                "enabled": channel_enabled(&settings, get, project_id, |route| route.marmot),
                "required": settings.marmot_enabled,
                "source": source_of(get, "ENABLE_MARMOT"),
            },
            "nip17": {
                "enabled": channel_enabled(&settings, get, project_id, |route| route.nip17),
                "required": !settings.marmot_enabled && settings.nip17_enabled,
                "source": source_of(get, "ENABLE_NIP17"),
            },
            "telegram": {
                "enabled": channel_enabled(&settings, get, project_id, |route| route.telegram),
                "required": false,
                "source": source_of(get, &format!("NOTIFY_{}_TELEGRAM", project_id.to_ascii_uppercase().replace('-', "_"))),
            },
            "webhook": {
                "enabled": channel_enabled(&settings, get, project_id, |route| route.webhook),
                "required": false,
                "source": "default",
            },
            "email": {
                "enabled": channel_enabled(&settings, get, project_id, |route| route.email),
                "required": false,
                "source": "default",
            },
        },
        "alertsEnabled": settings.alerts_enabled,
        "nip17Enabled": settings.nip17_enabled,
        "marmotEnabled": settings.marmot_enabled,
    })
}

pub fn attach_effective_routes(
    status: &mut Value,
    get: &impl Fn(&str) -> String,
    project_id: &str,
) {
    let catalog_recipient = status
        .get("recipientKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let catalog_sender = status.get("sender") == Some(&Value::Bool(true));
    let effective = effective_alert_routes(get, project_id, &catalog_recipient, catalog_sender);
    if let Some(object) = status.as_object_mut() {
        object.insert("effective".into(), effective);
    }
}

pub fn readiness_summary(status: &Value) -> String {
    let mut lines = Vec::new();
    if status.get("project") == Some(&Value::Bool(true)) {
        lines.push("The project is saved.".to_string());
    } else {
        lines.push("The project is not saved yet.".to_string());
    }
    if status.get("check") == Some(&Value::Bool(true)) {
        lines.push(
            "The monitor is saved. Ordinary checks stay paused until configuration is ready."
                .to_string(),
        );
    }
    if status.get("sender") == Some(&Value::Bool(true)) {
        lines.push("A dedicated sender is ready for this project.".to_string());
    }
    if status.get("recipient") == Some(&Value::Bool(true)) {
        lines.push("The recipient public key is saved.".to_string());
    }
    lines.push(match status.get("join").and_then(Value::as_str) {
        Some("joined") => "The recipient has joined and a push token is ready.".to_string(),
        Some("tokens_missing") => {
            "The recipient has joined, and no push token is ready. Ordinary alerts stay off."
                .to_string()
        }
        Some("invited") => "An invitation was sent. The recipient has not joined.".to_string(),
        Some("invitation_cancelled") => {
            "The invitation was cancelled. Ordinary alerts stay off, and setup does not create another sender.".to_string()
        }
        Some("not_joined") => "The authority has not seen the recipient join.".to_string(),
        _ => "The conversation authority could not be read. This is not treated as joined or as not joined.".to_string(),
    });
    if status.get("dnsPinning").and_then(Value::as_str) == Some("unavailable") {
        lines.push(CLOUDFLARE_DNS_LIMIT.to_string());
    }
    lines.push(match status.get("conversationAuthority").and_then(Value::as_str) {
        Some("established") => "The conversation is established on the authority.".to_string(),
        Some("local_only") => {
            "A group is saved only on this server. The authority has not established it, so it is not ready.".to_string()
        }
        Some("cancelled") => {
            "The invitation was cancelled. Setup does not open another conversation.".to_string()
        }
        Some("not_established") => "The authority has not established the conversation.".to_string(),
        _ => "The conversation authority could not be read. This is not treated as established.".to_string(),
    });
    if status.get("monitoring").and_then(Value::as_str) == Some("enabled") {
        lines.push("Monitoring is enabled. Ordinary alerts can run.".to_string());
    } else if status.get("alerts").and_then(Value::as_str) == Some("ready") {
        lines.push(
            "The recipient has joined and a push token is ready. Ordinary alerts stay paused until you enable monitoring after the test alert is accepted."
                .to_string(),
        );
    } else {
        lines.push("Ordinary alerts stay paused.".to_string());
    }
    lines.push(
        "Physical phone delivery is separate. Relay acceptance and push-trigger acceptance do not show it."
            .to_string(),
    );
    lines.join(" ")
}

/// A monitor the operator is creating or editing. Only HTTP checks are
/// accepted here. Other kinds stay on the advanced catalog until they can
/// be restricted the same way.
pub struct MonitorDraft<'a> {
    pub id: &'a str,
    pub project: &'a str,
    pub name: &'a str,
    pub url: &'a str,
    pub predicate: &'a str,
    pub predicate_equals: &'a str,
    pub interval_seconds: i64,
    pub failure_threshold: i64,
    pub recovery_threshold: i64,
    pub thresholds_set: bool,
    pub kind: &'a str,
    pub address: &'a str,
    pub record_type: &'a str,
    pub expected: &'a str,
    pub warn_days: i64,
    pub body_contains: &'a str,
    pub max_latency_ms: i64,
    pub expected_status: i64,
    pub severity: &'a str,
    pub public: bool,
    pub probe_credential: &'a str,
    pub sha256: &'a str,
    pub routing_profile: &'a str,
    pub hub_name: &'a str,
    pub hub_region: &'a str,
}

pub struct RouteDraft<'a> {
    pub recipient: &'a str,
    pub conversation: &'a str,
    pub group_name: &'a str,
    pub webhook_url: &'a str,
    pub email_credential: &'a str,
    pub email_recipients: &'a [String],
    pub telegram_credential: &'a str,
    pub telegram_chat: &'a str,
}

impl MonitorDraft<'_> {
    fn into_monitor(self, runtime: Runtime, trust: OperatorTrust) -> Result<LayerMonitor, String> {
        if !id_ok(self.id) || !name_ok(self.name) || !id_ok(self.project) {
            return Err("monitor is invalid".into());
        }
        if !(60..=86_400).contains(&self.interval_seconds)
            || !(1..=10).contains(&self.failure_threshold)
            || !(1..=10).contains(&self.recovery_threshold)
        {
            return Err("check thresholds are invalid".into());
        }
        let kind = canonical_kind(self.kind, self.predicate, self.predicate_equals)?;
        if runtime == Runtime::Cloudflare && matches!(kind, "tls_expiry" | "electrum") {
            return Err("check_kind_native_only".into());
        }
        if kind_needs_url(kind) {
            accept_operator_target(self.url, runtime, trust)?;
        }
        if kind_needs_address(kind)
            && (self.address.is_empty()
                || self.address.len() > 253
                || self
                    .address
                    .chars()
                    .any(|character| character.is_whitespace()))
        {
            return Err("address is invalid".into());
        }
        Ok(LayerMonitor {
            id: self.id.to_string(),
            project: self.project.to_string(),
            name: self.name.to_string(),
            kind: kind.to_string(),
            url: self.url.to_string(),
            predicate: self.predicate.to_string(),
            predicate_equals: self.predicate_equals.to_string(),
            interval_seconds: self.interval_seconds,
            failure_threshold: self.failure_threshold,
            recovery_threshold: self.recovery_threshold,
            thresholds_set: self.thresholds_set,
            address: self.address.to_string(),
            record_type: self.record_type.to_string(),
            expected: self.expected.to_string(),
            warn_days: self.warn_days,
            body_contains: self.body_contains.to_string(),
            max_latency_ms: self.max_latency_ms,
            expected_status: self.expected_status,
            severity: self.severity.to_string(),
            public: self.public,
            probe_credential: self.probe_credential.to_string(),
            sha256: self.sha256.to_string(),
            routing_profile: self.routing_profile.to_string(),
            hub_name: self.hub_name.to_string(),
            hub_region: self.hub_region.to_string(),
        })
    }
}

fn canonical_kind<'a>(
    kind: &'a str,
    predicate: &str,
    predicate_equals: &str,
) -> Result<&'a str, String> {
    let kind = if kind.is_empty() { "http" } else { kind };
    match kind {
        "http" | "http_json" => {
            if predicate.is_empty() {
                Ok("http")
            } else if predicate.starts_with('/') && !predicate_equals.is_empty() {
                Ok("http_json")
            } else {
                Err("check_kind_disabled".into())
            }
        }
        "tcp" | "dns" | "tls_expiry" | "signed_heartbeat" | "nostr_relay" | "blossom"
        | "lightning" | "electrum" | "esplora" | "alby_hub" | "btcpay" | "primal_ws" => Ok(kind),
        _ => Err("check_kind_disabled".into()),
    }
}

fn kind_needs_url(kind: &str) -> bool {
    matches!(
        kind,
        "http"
            | "http_json"
            | "nostr_relay"
            | "blossom"
            | "lightning"
            | "esplora"
            | "alby_hub"
            | "btcpay"
    )
}

fn kind_needs_address(kind: &str) -> bool {
    matches!(kind, "tcp" | "dns" | "tls_expiry" | "electrum")
}

impl RouteDraft<'_> {
    fn into_route(
        self,
        project_id: &str,
        known: &[KnownCredential],
        runtime: Runtime,
        trust: OperatorTrust,
    ) -> Result<LayerRoute, String> {
        if !self.recipient.is_empty() && !pubkey_ok(self.recipient) {
            return Err("recipient is invalid".into());
        }
        let conversation = if self.conversation.is_empty() || self.conversation == "direct" {
            "direct".to_string()
        } else if self.conversation == "group" && !self.group_name.trim().is_empty() {
            "group".to_string()
        } else {
            return Err("conversation mode is invalid".into());
        };
        if !self.webhook_url.is_empty() {
            accept_operator_target(self.webhook_url, runtime, trust)?;
        }
        if !self.email_credential.is_empty() {
            require_credential(known, self.email_credential, project_id, "email")?;
        }
        if !self.telegram_credential.is_empty() {
            require_credential(known, self.telegram_credential, project_id, "telegram")?;
        }
        for recipient in self.email_recipients {
            if !email_ok(recipient) {
                return Err("email recipient is invalid".into());
            }
        }
        if self.telegram_chat.len() > 64
            || self
                .telegram_chat
                .bytes()
                .any(|byte| !byte.is_ascii_graphic() || byte == b' ')
        {
            return Err("telegram chat is invalid".into());
        }
        Ok(LayerRoute {
            recipient: self.recipient.to_string(),
            conversation,
            group_name: self.group_name.trim().to_string(),
            webhook_url: self.webhook_url.to_string(),
            email_credential: self.email_credential.to_string(),
            email_recipients: self.email_recipients.to_vec(),
            telegram_credential: self.telegram_credential.to_string(),
            telegram_chat: self.telegram_chat.to_string(),
        })
    }
}

fn route_overlay(layer: &Layer) -> BTreeMap<String, String> {
    let mut overlay = BTreeMap::new();
    let mut recipients = serde_json::Map::new();
    let mut webhooks = serde_json::Map::new();
    let mut chats = serde_json::Map::new();
    let mut emails = serde_json::Map::new();
    for (project, route) in &layer.routes {
        let upper = binding_suffix(project);
        if !route.recipient.is_empty() {
            recipients.insert(project.clone(), json!(route.recipient));
            overlay.insert(format!("NOTIFY_{upper}_NIP17"), "true".into());
            overlay.insert(format!("NOTIFY_{upper}_MARMOT"), "true".into());
            if route.conversation == "group" {
                overlay.insert(format!("MARMOT_{upper}_CONVERSATION_MODE"), "group".into());
                overlay.insert(
                    format!("MARMOT_{upper}_GROUP_NAME"),
                    route.group_name.clone(),
                );
            } else {
                overlay.insert(format!("MARMOT_{upper}_CONVERSATION_MODE"), "direct".into());
            }
        }
        if !route.webhook_url.is_empty() {
            webhooks.insert(project.clone(), json!(route.webhook_url));
            overlay.insert(format!("NOTIFY_{upper}_WEBHOOK"), "true".into());
        }
        if !route.email_credential.is_empty() {
            overlay.insert(
                format!("EMAIL_SUBMIT_TOKEN_{upper}"),
                route.email_credential.clone(),
            );
            emails.insert(project.clone(), json!(route.email_recipients));
            overlay.insert(format!("NOTIFY_{upper}_EMAIL"), "true".into());
        }
        if !route.telegram_credential.is_empty() && !route.telegram_chat.is_empty() {
            overlay.insert(
                format!("TELEGRAM_BOT_TOKEN_{upper}"),
                route.telegram_credential.clone(),
            );
            chats.insert(project.clone(), json!(route.telegram_chat));
            overlay.insert(format!("NOTIFY_{upper}_TELEGRAM"), "true".into());
        }
    }
    if !recipients.is_empty() {
        overlay.insert(
            "PROJECT_RECIPIENTS".into(),
            Value::Object(recipients).to_string(),
        );
    }
    if !webhooks.is_empty() {
        overlay.insert("WEBHOOKS".into(), Value::Object(webhooks).to_string());
    }
    if !chats.is_empty() {
        overlay.insert("TELEGRAM_CHAT_IDS".into(), Value::Object(chats).to_string());
    }
    if !emails.is_empty() {
        overlay.insert("EMAIL_RECIPIENTS".into(), Value::Object(emails).to_string());
    }
    overlay
}

fn merge_maps(base: &str, extra: &str) -> String {
    if extra.is_empty() {
        return base.to_string();
    }
    let Ok(mut left) = serde_json::from_str::<serde_json::Map<String, Value>>(base) else {
        return extra.to_string();
    };
    let Ok(right) = serde_json::from_str::<serde_json::Map<String, Value>>(extra) else {
        return base.to_string();
    };
    for (key, value) in right {
        left.insert(key, value);
    }
    Value::Object(left).to_string()
}

fn accept_operator_target(raw: &str, runtime: Runtime, trust: OperatorTrust) -> Result<(), String> {
    let url = assert_operator_url(raw).map_err(|error| error.message.to_string())?;
    let host = url.host_str().unwrap_or("");
    if runtime == Runtime::Cloudflare
        && operator_host_is_name(host)
        && trust == OperatorTrust::Hosted
    {
        return Err(
            "This runtime cannot pin DNS. A URL-string check does not prevent rebinding, so a hosted target cannot be a hostname here."
                .into(),
        );
    }
    Ok(())
}

fn check_layer(
    layer: &Layer,
    runtime: Runtime,
    known: &[KnownCredential],
    trust: OperatorTrust,
) -> Result<(), String> {
    if layer.version != 1 || layer.layer != LAYER {
        return Err("catalog layer is invalid".into());
    }
    let mut projects = BTreeSet::new();
    for project in &layer.projects {
        if !id_ok(&project.id) || !name_ok(&project.name) || !projects.insert(project.id.clone()) {
            return Err("project is invalid".into());
        }
        if !project.sender_credential.is_empty() {
            require_credential(
                known,
                &project.sender_credential,
                &project.id,
                "nostr_sender",
            )
            .or_else(|error| {
                if known.is_empty() && credential_id_ok(&project.sender_credential) {
                    Ok(())
                } else {
                    Err(error)
                }
            })?;
        }
    }
    let mut monitors = BTreeSet::new();
    for monitor in &layer.monitors {
        if !id_ok(&monitor.id)
            || !name_ok(&monitor.name)
            || !monitors.insert(monitor.id.clone())
            || layer.removed_monitors.iter().any(|id| id == &monitor.id)
        {
            return Err("monitor is invalid".into());
        }
        if canonical_kind(&monitor.kind, &monitor.predicate, &monitor.predicate_equals).is_err() {
            return Err("check_kind_disabled".into());
        }
        if runtime == Runtime::Cloudflare
            && matches!(monitor.kind.as_str(), "tls_expiry" | "electrum")
        {
            return Err("check_kind_native_only".into());
        }
        if kind_needs_url(&monitor.kind) {
            accept_operator_target(&monitor.url, runtime, trust)?;
        }
        if kind_needs_address(&monitor.kind) && monitor.address.is_empty() {
            return Err("address is invalid".into());
        }
        if !(60..=86_400).contains(&monitor.interval_seconds)
            || !(1..=10).contains(&monitor.failure_threshold)
            || !(1..=10).contains(&monitor.recovery_threshold)
        {
            return Err("check thresholds are invalid".into());
        }
        if monitor.kind == "http_json"
            && (!monitor.predicate.starts_with('/') || monitor.predicate_equals.is_empty())
        {
            return Err("monitor is invalid".into());
        }
        if monitor.kind == "blossom"
            && (monitor.sha256.len() != 64
                || !monitor.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()))
        {
            return Err("blossom digest is invalid".into());
        }
        if monitor.probe_credential.contains("nsec1")
            || monitor.sha256.contains("nsec1")
            || monitor.routing_profile.contains("nsec1")
        {
            return Err("catalog document contains a credential secret".into());
        }
        if !monitor.probe_credential.is_empty()
            && !known.is_empty()
            && !known.iter().any(|credential| {
                credential.usable
                    && credential.purpose == "probe"
                    && credential.id == monitor.probe_credential
                    && credential.project_id == monitor.project
            })
        {
            return Err("probe credential is missing".into());
        }
    }
    for (project, route) in &layer.routes {
        if !id_ok(project) {
            return Err("route is invalid".into());
        }
        if !route.webhook_url.is_empty() {
            accept_operator_target(&route.webhook_url, runtime, trust)?;
        }
        if route.conversation == "group" && route.group_name.trim().is_empty() {
            return Err("conversation mode is invalid".into());
        }
        for (credential, purpose) in [
            (route.email_credential.as_str(), "email"),
            (route.telegram_credential.as_str(), "telegram"),
        ] {
            if credential.is_empty() {
                continue;
            }
            if known.is_empty() {
                if !credential_id_ok(credential) {
                    return Err("credential is missing".into());
                }
            } else {
                require_credential(known, credential, project, purpose)?;
            }
        }
    }
    for (project, trial) in &layer.trials {
        if !id_ok(project)
            || (!trial.alert_id.is_empty() && !alert_id_ok(&trial.alert_id))
            || trial.alert_id.contains("nsec1")
            || trial.recipient.contains("nsec1")
            || trial.sender_credential.contains("nsec1")
        {
            return Err("test alert is invalid".into());
        }
    }
    for (key, value) in &layer.bindings {
        if !binding_ok(key)
            || reserved_binding(key)
            || value.len() > 2048
            || value.contains('\n')
            || value.contains("nsec1")
        {
            return Err("binding is invalid".into());
        }
    }
    let document = layer_text(layer);
    if document.contains("nsec1") {
        return Err("catalog document contains a credential secret".into());
    }
    Ok(())
}

fn require_credential(
    known: &[KnownCredential],
    id: &str,
    project_id: &str,
    purpose: &str,
) -> Result<(), String> {
    let credential = known
        .iter()
        .find(|credential| credential.id == id)
        .ok_or_else(|| "credential is missing".to_string())?;
    if !credential.usable {
        return Err("credential is not usable".into());
    }
    if credential.project_id != project_id {
        return Err("credential_project_mismatch".into());
    }
    if credential.purpose != purpose {
        return Err("credential_purpose_mismatch".into());
    }
    Ok(())
}

fn known_monitor(layer: &Layer, base: &BaseIndex, id: &str) -> bool {
    base.monitors.contains_key(id) || layer.monitors.iter().any(|monitor| monitor.id == id)
}

fn finish(layer: Layer, runtime: Runtime, trust: OperatorTrust) -> Result<String, String> {
    check_layer(&layer, runtime, &[], trust)?;
    Ok(layer_text(&layer))
}

fn parse(raw: &str) -> Result<Layer, String> {
    if raw.trim().is_empty() {
        return Ok(Layer::default());
    }
    serde_json::from_str(raw).map_err(|_| "catalog layer is invalid".to_string())
}

fn layer_text(layer: &Layer) -> String {
    serde_json::to_string(layer).unwrap_or_else(|_| "{}".to_string())
}

fn on_key(id: &str) -> String {
    format!("OPERATOR_ON_{}", binding_suffix(id))
}

fn url_key(id: &str) -> String {
    format!("OPERATOR_URL_{}", binding_suffix(id))
}

fn addr_key(id: &str) -> String {
    format!("OPERATOR_ADDR_{}", binding_suffix(id))
}

fn write_target_bindings(layer: &mut Layer, monitor: &LayerMonitor) {
    if kind_needs_url(&monitor.kind) {
        layer
            .bindings
            .insert(url_key(&monitor.id), monitor.url.clone());
    }
    if kind_needs_address(&monitor.kind) {
        layer
            .bindings
            .insert(addr_key(&monitor.id), monitor.address.clone());
    }
    if !monitor.probe_credential.is_empty() {
        layer
            .bindings
            .insert(secret_key(&monitor.id), monitor.probe_credential.clone());
    }
    if !monitor.sha256.is_empty() {
        layer
            .bindings
            .insert(sha_key(&monitor.id), monitor.sha256.clone());
    }
    if !monitor.routing_profile.is_empty() {
        layer
            .bindings
            .insert(profile_key(&monitor.id), monitor.routing_profile.clone());
    }
    if !monitor.hub_name.is_empty() {
        layer
            .bindings
            .insert(hub_key(&monitor.id), monitor.hub_name.clone());
    }
    if !monitor.hub_region.is_empty() {
        layer
            .bindings
            .insert(region_key(&monitor.id), monitor.hub_region.clone());
    }
}

fn sha_key(id: &str) -> String {
    format!("OPERATOR_SHA_{}", binding_suffix(id))
}

fn profile_key(id: &str) -> String {
    format!("OPERATOR_PROFILE_{}", binding_suffix(id))
}

fn hub_key(id: &str) -> String {
    format!("OPERATOR_HUB_{}", binding_suffix(id))
}

fn region_key(id: &str) -> String {
    format!("OPERATOR_REGION_{}", binding_suffix(id))
}

fn binding_suffix(id: &str) -> String {
    id.chars()
        .map(|character| {
            if character == '-' {
                '_'
            } else {
                character.to_ascii_uppercase()
            }
        })
        .collect()
}

fn id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn name_ok(name: &str) -> bool {
    (1..=80).contains(&name.len())
        && !name.chars().any(|character| character.is_control())
        && !name.contains("nsec1")
}

fn reserved_binding(key: &str) -> bool {
    crate::trust::process_owned(key)
}

fn binding_ok(key: &str) -> bool {
    (1..=80).contains(&key.len())
        && key.as_bytes()[0].is_ascii_uppercase()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn credential_id_ok(id: &str) -> bool {
    id.starts_with("cred-") && id_ok(&id.replacen("cred-", "c", 1))
}

fn pubkey_ok(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn email_ok(value: &str) -> bool {
    let mut parts = value.split('@');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(local), Some(domain), None) => {
            !local.is_empty()
                && domain.contains('.')
                && value.len() <= 254
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() && byte != b' ')
        }
        _ => false,
    }
}

type MonitorParts = (
    CheckKind,
    Option<HttpCheckSpec>,
    Option<NetCheckSpec>,
    Option<NostrRelaySpec>,
    Option<BlossomSpec>,
    Option<ChainCheckSpec>,
    Option<EsploraSpec>,
    Option<VendorId>,
);

impl LayerMonitor {
    fn definition(&self) -> MonitorDefinition {
        let (kind, http, net, nostr, blossom, chain, esplora, vendor) = self.parts();
        MonitorDefinition {
            id: self.id.clone().into(),
            project_id: self.project.clone().into(),
            kind,
            display_name: self.name.clone().into(),
            enable_var: on_key(&self.id).into(),
            interval_seconds: self.interval_seconds,
            failure_threshold: self.failure_threshold,
            recovery_threshold: self.recovery_threshold,
            unknown_threshold: 2,
            severity: if self.severity == "warning" {
                Severity::Warning
            } else {
                Severity::Critical
            },
            incident_on_degraded: matches!(self.kind.as_str(), "signed_heartbeat" | "tls_expiry"),
            runbook_path: format!("/{}", self.project).into(),
            http,
            net,
            nostr,
            blossom,
            chain,
            esplora,
            version_vendor: vendor,
            public: self.public,
        }
    }

    fn parts(&self) -> MonitorParts {
        let http = self.http_spec();
        match self.kind.as_str() {
            "http_json" => (
                CheckKind::HttpJson,
                http,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            "tcp" => (
                CheckKind::Tcp,
                None,
                Some(NetCheckSpec::Tcp(TcpCheckSpec {
                    address_var: addr_key(&self.id).into(),
                    timeout_ms: None,
                })),
                None,
                None,
                None,
                None,
                None,
            ),
            "dns" => (
                CheckKind::Dns,
                None,
                Some(NetCheckSpec::Dns(DnsCheckSpec {
                    name_var: addr_key(&self.id).into(),
                    record_type: dns_record(&self.record_type),
                    expected: if self.expected.is_empty() {
                        Vec::new()
                    } else {
                        vec![self.expected.clone().into()]
                    },
                })),
                None,
                None,
                None,
                None,
                None,
            ),
            "tls_expiry" => (
                CheckKind::TlsExpiry,
                None,
                Some(NetCheckSpec::TlsExpiry(TlsCheckSpec {
                    address_var: addr_key(&self.id).into(),
                    warn_days: if self.warn_days > 0 {
                        self.warn_days
                    } else {
                        14
                    },
                })),
                None,
                None,
                None,
                None,
                None,
            ),
            "signed_heartbeat" => (
                CheckKind::SignedHeartbeat,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            "nostr_relay" => (
                CheckKind::NostrRelay,
                None,
                None,
                Some(NostrRelaySpec {
                    url_var: url_key(&self.id).into(),
                    require_nips: Vec::new(),
                    max_latency_ms: positive(self.max_latency_ms),
                    expect_auth: None,
                    active: false,
                    identity_var: String::new().into(),
                }),
                None,
                None,
                None,
                None,
            ),
            "blossom" => (
                CheckKind::Blossom,
                None,
                None,
                None,
                Some(BlossomSpec {
                    url_var: url_key(&self.id).into(),
                    sha256_var: sha_key(&self.id).into(),
                    max_bytes: 65_536,
                    upload: false,
                    identity_var: String::new().into(),
                }),
                None,
                None,
                None,
            ),
            "lightning" => (
                CheckKind::Lightning,
                None,
                None,
                None,
                None,
                Some(ChainCheckSpec::Lightning(LightningSpec {
                    url_var: url_key(&self.id).into(),
                    macaroon_var: secret_key(&self.id).into(),
                })),
                None,
                None,
            ),
            "electrum" => (
                CheckKind::Electrum,
                None,
                None,
                None,
                None,
                Some(ChainCheckSpec::Electrum(ElectrumSpec {
                    address_var: addr_key(&self.id).into(),
                })),
                None,
                None,
            ),
            "esplora" => (
                CheckKind::Esplora,
                None,
                None,
                None,
                None,
                None,
                Some(EsploraSpec {
                    url_var: url_key(&self.id).into(),
                    max_tip_age_seconds: 90 * 60,
                }),
                None,
            ),
            "alby_hub" => (
                CheckKind::AlbyHub,
                http,
                None,
                None,
                None,
                None,
                None,
                Some(VendorId::AlbyHub),
            ),
            "btcpay" => (
                CheckKind::Btcpay,
                http,
                None,
                None,
                None,
                None,
                None,
                Some(VendorId::BtcpayServer),
            ),
            "primal_ws" => (
                CheckKind::PrimalWs,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            _ => (CheckKind::Http, http, None, None, None, None, None, None),
        }
    }

    fn http_spec(&self) -> Option<HttpCheckSpec> {
        let predicates = if self.predicate.is_empty() {
            Vec::new()
        } else {
            vec![JsonPredicate {
                pointer: self.predicate.clone().into(),
                equals: serde_json::Value::String(self.predicate_equals.clone()),
            }]
        };
        let path = assert_operator_url(&self.url)
            .ok()
            .map(|url| {
                let path = url.path().to_string();
                if path.is_empty() {
                    "/".to_string()
                } else {
                    path
                }
            })
            .unwrap_or_else(|| "/".to_string());
        let status = if (100..=599).contains(&self.expected_status) {
            self.expected_status as u16
        } else {
            200
        };
        Some(HttpCheckSpec {
            url_var: url_key(&self.id).into(),
            expected_path: path.into(),
            expected_statuses: vec![status],
            predicates,
            max_bytes: 65_536,
            bearer_secret: if self.probe_credential.is_empty() {
                None
            } else {
                Some(secret_key(&self.id).into())
            },
            status_from_body: None,
            timeout_ms: None,
            liveness: None,
            dependencies: Vec::new(),
            service: None,
            body_contains: if self.body_contains.is_empty() {
                None
            } else {
                Some(self.body_contains.clone().into())
            },
            max_latency_ms: positive(self.max_latency_ms),
        })
    }
}

fn positive(value: i64) -> Option<i64> {
    if value > 0 {
        Some(value)
    } else {
        None
    }
}

fn dns_record(value: &str) -> DnsRecordType {
    match value {
        "AAAA" => DnsRecordType::Aaaa,
        "CNAME" => DnsRecordType::Cname,
        "MX" => DnsRecordType::Mx,
        "NS" => DnsRecordType::Ns,
        "TXT" => DnsRecordType::Txt,
        _ => DnsRecordType::A,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Layer {
    version: u8,
    layer: String,
    #[serde(default)]
    projects: Vec<LayerProject>,
    #[serde(default)]
    monitors: Vec<LayerMonitor>,
    #[serde(default)]
    paused: Vec<String>,
    #[serde(default)]
    removed_monitors: Vec<String>,
    #[serde(default)]
    bindings: BTreeMap<String, String>,
    #[serde(default)]
    routes: BTreeMap<String, LayerRoute>,
    #[serde(default)]
    trials: BTreeMap<String, SetupTrial>,
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            version: 1,
            layer: LAYER.to_string(),
            projects: Vec::new(),
            monitors: Vec::new(),
            paused: Vec::new(),
            removed_monitors: Vec::new(),
            bindings: BTreeMap::new(),
            routes: BTreeMap::new(),
            trials: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LayerProject {
    id: String,
    name: String,
    #[serde(default)]
    sender_credential: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LayerMonitor {
    id: String,
    project: String,
    name: String,
    kind: String,
    url: String,
    #[serde(default)]
    predicate: String,
    #[serde(default)]
    predicate_equals: String,
    #[serde(default = "default_interval")]
    interval_seconds: i64,
    #[serde(default = "default_failure")]
    failure_threshold: i64,
    #[serde(default = "default_recovery")]
    recovery_threshold: i64,
    #[serde(default)]
    thresholds_set: bool,
    #[serde(default)]
    address: String,
    #[serde(default)]
    record_type: String,
    #[serde(default)]
    expected: String,
    #[serde(default = "default_warn_days")]
    warn_days: i64,
    #[serde(default)]
    body_contains: String,
    #[serde(default)]
    max_latency_ms: i64,
    #[serde(default = "default_status")]
    expected_status: i64,
    #[serde(default)]
    severity: String,
    #[serde(default)]
    public: bool,
    #[serde(default)]
    probe_credential: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    routing_profile: String,
    #[serde(default)]
    hub_name: String,
    #[serde(default)]
    hub_region: String,
}

fn default_warn_days() -> i64 {
    14
}

fn default_status() -> i64 {
    200
}

fn default_interval() -> i64 {
    60
}

fn default_failure() -> i64 {
    2
}

fn default_recovery() -> i64 {
    2
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetupTrial {
    #[serde(default)]
    sender_credential: String,
    #[serde(default)]
    recipient: String,
    #[serde(default)]
    conversation: String,
    #[serde(default)]
    alert_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LayerRoute {
    #[serde(default)]
    recipient: String,
    #[serde(default)]
    conversation: String,
    #[serde(default)]
    group_name: String,
    #[serde(default)]
    webhook_url: String,
    #[serde(default)]
    email_credential: String,
    #[serde(default)]
    email_recipients: Vec<String>,
    #[serde(default)]
    telegram_credential: String,
    #[serde(default)]
    telegram_chat: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> BaseIndex {
        BaseIndex {
            projects: BTreeSet::from(["smartflowsocial".into()]),
            monitors: BTreeMap::from([("sfs-web".into(), "ENABLE_SFS_WEB".into())]),
        }
    }

    #[test]
    fn operator_adds_a_monitor_without_replacing_the_base() {
        let created = create_project(
            blank_layer().as_str(),
            "orders",
            "Orders",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let added = add_monitor(
            &created,
            MonitorDraft {
                id: "orders-api",
                project: "orders",
                name: "Orders API",
                url: "https://1.1.1.1/health",
                predicate: "",
                predicate_equals: "",
                interval_seconds: 60,
                failure_threshold: 2,
                recovery_threshold: 2,
                thresholds_set: false,
                kind: "http",
                address: "",
                record_type: "A",
                expected: "",
                warn_days: 14,
                body_contains: "",
                max_latency_ms: 0,
                expected_status: 200,
                severity: "critical",
                public: false,
                probe_credential: "",
                sha256: "",
                routing_profile: "",
                hub_name: "",
                hub_region: "",
            },
            &index(),
            Runtime::Cloudflare,
            OperatorTrust::Trusted,
        )
        .unwrap();
        assert!(!added.contains("nsec1"));
        let merged = merge(Vec::new(), Vec::new(), &added, Runtime::Cloudflare).unwrap();
        assert_eq!(merged.monitors.len(), 1);
        assert_eq!(
            merged
                .overlay
                .get("OPERATOR_URL_ORDERS_API")
                .map(String::as_str),
            Some("https://1.1.1.1/health")
        );
    }

    #[test]
    fn operator_urls_reject_private_metadata_and_unpinnable_names() {
        let created = create_project(
            blank_layer().as_str(),
            "orders",
            "Orders",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        for url in [
            "http://1.1.1.1/health",
            "https://169.254.169.254/",
            "https://metadata.google.internal/",
            "https://user:pass@1.1.1.1/",
            "https://127.0.0.1/",
        ] {
            let error = add_monitor(
                &created,
                MonitorDraft {
                    id: "orders-api",
                    project: "orders",
                    name: "Orders API",
                    url,
                    predicate: "",
                    predicate_equals: "",
                    interval_seconds: 60,
                    failure_threshold: 2,
                    recovery_threshold: 2,
                    thresholds_set: false,
                    kind: "http",
                    address: "",
                    record_type: "A",
                    expected: "",
                    warn_days: 14,
                    body_contains: "",
                    max_latency_ms: 0,
                    expected_status: 200,
                    severity: "critical",
                    public: false,
                    probe_credential: "",
                    sha256: "",
                    routing_profile: "",
                    hub_name: "",
                    hub_region: "",
                },
                &index(),
                Runtime::Native,
                OperatorTrust::Trusted,
            )
            .unwrap_err();
            assert_ne!(error, "ok", "{url}");
        }
        let trusted = add_monitor(
            &created,
            MonitorDraft {
                id: "orders-api",
                project: "orders",
                name: "Orders API",
                url: "https://example.com/health",
                predicate: "",
                predicate_equals: "",
                interval_seconds: 60,
                failure_threshold: 2,
                recovery_threshold: 2,
                thresholds_set: false,
                kind: "http",
                address: "",
                record_type: "A",
                expected: "",
                warn_days: 14,
                body_contains: "",
                max_latency_ms: 0,
                expected_status: 200,
                severity: "critical",
                public: false,
                probe_credential: "",
                sha256: "",
                routing_profile: "",
                hub_name: "",
                hub_region: "",
            },
            &index(),
            Runtime::Cloudflare,
            OperatorTrust::Trusted,
        );
        assert!(trusted.is_ok(), "{}", trusted.unwrap_err());
        let hosted = add_monitor(
            &created,
            MonitorDraft {
                id: "orders-api",
                project: "orders",
                name: "Orders API",
                url: "https://example.com/health",
                predicate: "",
                predicate_equals: "",
                interval_seconds: 60,
                failure_threshold: 2,
                recovery_threshold: 2,
                thresholds_set: false,
                kind: "http",
                address: "",
                record_type: "A",
                expected: "",
                warn_days: 14,
                body_contains: "",
                max_latency_ms: 0,
                expected_status: 200,
                severity: "critical",
                public: false,
                probe_credential: "",
                sha256: "",
                routing_profile: "",
                hub_name: "",
                hub_region: "",
            },
            &index(),
            Runtime::Cloudflare,
            OperatorTrust::Hosted,
        );
        let hosted_error = hosted.unwrap_err();
        assert!(hosted_error.contains("cannot pin DNS"), "{hosted_error}");
        assert!(hosted_error.contains("does not prevent"), "{hosted_error}");
        assert!(!hosted_error.contains("prevents DNS rebinding"));
        assert!(add_monitor(
            &created,
            MonitorDraft {
                id: "orders-api",
                project: "orders",
                name: "Orders API",
                url: "https://example.com/health",
                predicate: "",
                predicate_equals: "",
                interval_seconds: 60,
                failure_threshold: 2,
                recovery_threshold: 2,
                thresholds_set: false,
                kind: "http",
                address: "",
                record_type: "A",
                expected: "",
                warn_days: 14,
                body_contains: "",
                max_latency_ms: 0,
                expected_status: 200,
                severity: "critical",
                public: false,
                probe_credential: "",
                sha256: "",
                routing_profile: "",
                hub_name: "",
                hub_region: "",
            },
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .is_ok());
        assert!(add_monitor(
            &created,
            MonitorDraft {
                id: "orders-hosted",
                project: "orders",
                name: "Orders hosted",
                url: "https://169.254.169.254/",
                predicate: "",
                predicate_equals: "",
                interval_seconds: 60,
                failure_threshold: 2,
                recovery_threshold: 2,
                thresholds_set: false,
                kind: "http",
                address: "",
                record_type: "A",
                expected: "",
                warn_days: 14,
                body_contains: "",
                max_latency_ms: 0,
                expected_status: 200,
                severity: "critical",
                public: false,
                probe_credential: "",
                sha256: "",
                routing_profile: "",
                hub_name: "",
                hub_region: "",
            },
            &index(),
            Runtime::Native,
            OperatorTrust::Hosted,
        )
        .is_err());
    }

    #[test]
    fn disabled_check_kinds_stay_off_the_operator_path() {
        let created = create_project(
            blank_layer().as_str(),
            "orders",
            "Orders",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let error = add_monitor(
            &created,
            MonitorDraft {
                id: "orders-relay",
                project: "orders",
                name: "Relay",
                url: "https://1.1.1.1/",
                interval_seconds: 60,
                failure_threshold: 2,
                recovery_threshold: 2,
                thresholds_set: false,
                kind: "http",
                address: "",
                record_type: "A",
                expected: "",
                warn_days: 14,
                body_contains: "",
                max_latency_ms: 0,
                expected_status: 200,
                severity: "critical",
                public: false,
                probe_credential: "",
                sha256: "",
                routing_profile: "",
                hub_name: "",
                hub_region: "",
                predicate: "nostr_relay",
                predicate_equals: "",
            },
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap_err();
        assert_eq!(error, "check_kind_disabled");
    }

    #[test]
    fn pause_resume_and_remove_keep_history_ids() {
        let created = create_project(
            blank_layer().as_str(),
            "orders",
            "Orders",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let added = add_monitor(
            &created,
            MonitorDraft {
                id: "orders-api",
                project: "orders",
                name: "Orders API",
                url: "https://1.1.1.1/health",
                predicate: "",
                predicate_equals: "",
                interval_seconds: 60,
                failure_threshold: 2,
                recovery_threshold: 2,
                thresholds_set: false,
                kind: "http",
                address: "",
                record_type: "A",
                expected: "",
                warn_days: 14,
                body_contains: "",
                max_latency_ms: 0,
                expected_status: 200,
                severity: "critical",
                public: false,
                probe_credential: "",
                sha256: "",
                routing_profile: "",
                hub_name: "",
                hub_region: "",
            },
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let paused = pause_monitor(
            &added,
            "orders-api",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let merged = merge(Vec::new(), Vec::new(), &paused, Runtime::Native).unwrap();
        assert_eq!(
            merged
                .overlay
                .get("OPERATOR_ON_ORDERS_API")
                .map(String::as_str),
            Some("false")
        );
        let resumed = resume_monitor(
            &paused,
            "orders-api",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let merged = merge(Vec::new(), Vec::new(), &resumed, Runtime::Native).unwrap();
        assert_eq!(
            merged
                .overlay
                .get("OPERATOR_ON_ORDERS_API")
                .map(String::as_str),
            Some("true")
        );
        let removed = remove_monitor(
            &resumed,
            "orders-api",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let merged = merge(Vec::new(), Vec::new(), &removed, Runtime::Native).unwrap();
        assert!(merged.monitors.is_empty());
        assert!(removed.contains("orders-api"));
    }

    #[test]
    fn resolve_setting_merges_routes_and_opens_a_credential_reference() {
        let mut overlay = BTreeMap::new();
        overlay.insert(
            "PROJECT_RECIPIENTS".into(),
            r#"{"orders":"aa"}"#.to_string(),
        );
        overlay.insert("OPERATOR_URL_ORDERS_API".into(), "https://1.1.1.1/".into());
        let mut credentials = HashMap::new();
        credentials.insert("cred-sender-abc".into(), "secret-material".into());
        let env = |key: &str| match key {
            "PROJECT_RECIPIENTS" => r#"{"desk":"bb"}"#.to_string(),
            "SENDER" => "cred-sender-abc".into(),
            _ => String::new(),
        };
        let recipients = resolve_setting("PROJECT_RECIPIENTS", &env, &overlay, &credentials);
        assert!(recipients.contains("orders"));
        assert!(recipients.contains("desk"));
        assert_eq!(
            resolve_setting("SENDER", &env, &overlay, &credentials),
            "secret-material"
        );
        assert_eq!(
            resolve_setting("OPERATOR_URL_ORDERS_API", &env, &overlay, &credentials),
            "https://1.1.1.1/"
        );
    }

    #[test]
    fn an_operator_layer_cannot_replace_the_executing_revision() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let mut overlay = BTreeMap::new();
        overlay.insert("WATCHDOG_REVISION".into(), "a".repeat(40));
        let mut credentials = HashMap::new();
        credentials.insert("WATCHDOG_REVISION".into(), "b".repeat(40));
        let env = |key: &str| {
            if key == "WATCHDOG_REVISION" {
                sha.to_string()
            } else {
                String::new()
            }
        };
        assert_eq!(
            resolve_setting("WATCHDOG_REVISION", &env, &overlay, &credentials),
            sha
        );
        let mut layer = Layer::default();
        layer
            .bindings
            .insert("WATCHDOG_REVISION".into(), sha.into());
        assert_eq!(
            check_layer(&layer, Runtime::Native, &[], OperatorTrust::Trusted).unwrap_err(),
            "binding is invalid"
        );
    }

    #[test]
    fn a_sender_cannot_be_used_as_another_projects_email_token() {
        let created = create_project(
            blank_layer().as_str(),
            "orders",
            "Orders",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let known = [KnownCredential {
            id: "cred-sender-aaaaaaaaaaaaaaaa".into(),
            project_id: "orders".into(),
            purpose: "nostr_sender".into(),
            usable: true,
        }];
        let error = set_route(
            &created,
            "orders",
            RouteDraft {
                recipient: "",
                conversation: "direct",
                group_name: "",
                webhook_url: "",
                email_credential: "cred-sender-aaaaaaaaaaaaaaaa",
                email_recipients: &["ops@example.com".into()],
                telegram_credential: "",
                telegram_chat: "",
            },
            &index(),
            &known,
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap_err();
        assert_eq!(error, "credential_purpose_mismatch");
    }

    #[test]
    fn direct_conversation_is_the_default() {
        let created = create_project(
            blank_layer().as_str(),
            "orders",
            "Orders",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let updated = set_route(
            &created,
            "orders",
            RouteDraft {
                recipient: "ab".repeat(32).as_str(),
                conversation: "",
                group_name: "",
                webhook_url: "",
                email_credential: "",
                email_recipients: &[],
                telegram_credential: "",
                telegram_chat: "",
            },
            &index(),
            &[],
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let merged = merge(Vec::new(), Vec::new(), &updated, Runtime::Native).unwrap();
        assert_eq!(
            merged
                .overlay
                .get("MARMOT_ORDERS_CONVERSATION_MODE")
                .map(String::as_str),
            Some("direct")
        );
        let missing = unseen("not_observed");
        let status = onboarding(&updated, "orders", &[], Runtime::Cloudflare, missing);
        assert_eq!(status["conversation"], "direct");
        assert_eq!(status["join"], "not_observed");
        assert_eq!(status["alerts"], "paused");
        assert!(status["summary"]
            .as_str()
            .unwrap()
            .contains("could not be read"));
        assert!(status["dnsLimit"]
            .as_str()
            .unwrap()
            .contains("does not prevent"));
        let joined = observe_authority(&json!({
            "binding": "authenticated",
            "conversationReady": true,
            "canonicalMembership": true,
            "recipientTokenReady": true,
            "welcomeAccepted": true,
        }));
        assert_eq!(joined.join, "joined");
        let cancelled = observe_authority(&json!({
            "binding": "authenticated",
            "conversationReady": false,
            "pendingMigration": {"migrationStatus": "cancelled"},
        }));
        assert_eq!(cancelled.join, "invitation_cancelled");
        let tokens = observe_authority(&json!({
            "binding": "authenticated",
            "conversationReady": true,
            "recipientTokenReady": false,
            "welcomeAccepted": true,
        }));
        assert_eq!(tokens.join, "tokens_missing");
        assert_eq!(
            observe_authority(&json!({"binding": "unavailable"})).join,
            "not_observed"
        );
    }

    fn draft<'a>(id: &'a str, url: &'a str) -> MonitorDraft<'a> {
        MonitorDraft {
            id,
            project: "orders",
            name: "Orders API",
            url,
            predicate: "",
            predicate_equals: "",
            interval_seconds: 90,
            failure_threshold: 3,
            recovery_threshold: 2,
            thresholds_set: true,
            kind: "http",
            address: "",
            record_type: "A",
            expected: "",
            warn_days: 14,
            body_contains: "",
            max_latency_ms: 0,
            expected_status: 200,
            severity: "critical",
            public: false,
            probe_credential: "",
            sha256: "",
            routing_profile: "",
            hub_name: "",
            hub_region: "",
        }
    }

    #[test]
    fn thresholds_are_saved_and_a_local_group_is_not_established() {
        let created = create_project(
            blank_layer().as_str(),
            "orders",
            "Orders",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let added = add_monitor(
            &created,
            draft("orders-api", "https://1.1.1.1/health"),
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let merged = merge(Vec::new(), Vec::new(), &added, Runtime::Native).unwrap();
        let monitor = merged
            .monitors
            .iter()
            .find(|monitor| monitor.id.as_ref() == "orders-api")
            .unwrap();
        assert_eq!(monitor.interval_seconds, 90);
        assert_eq!(monitor.failure_threshold, 3);
        assert_eq!(monitor.recovery_threshold, 2);
        let grouped = set_route(
            &added,
            "orders",
            RouteDraft {
                recipient: "ab".repeat(32).as_str(),
                conversation: "group",
                group_name: "Alerts",
                webhook_url: "",
                email_credential: "",
                email_recipients: &[],
                telegram_credential: "",
                telegram_chat: "",
            },
            &index(),
            &[],
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let local = observe_authority(&json!({
            "binding": "authenticated",
            "conversationReady": true,
            "canonicalMembership": false,
            "recipientTokenReady": true,
            "welcomeAccepted": true,
        }));
        let status = onboarding(&grouped, "orders", &[], Runtime::Native, local);
        assert_eq!(status["conversation"], "group");
        assert_eq!(status["conversationAuthority"], "local_only");
        assert_eq!(
            release_decision(
                &status,
                Some("relay_accepted"),
                Some("relay_accepted"),
                "relay_accepted",
                Some(ENABLE_WITHOUT_ACCEPTED_TEST)
            ),
            Err("alerts_not_ready")
        );
        let authority = observe_authority(&json!({
            "binding": "authenticated",
            "conversationReady": true,
            "canonicalMembership": true,
            "configuredConversationMode": "group",
            "recipientTokenReady": true,
            "welcomeAccepted": true,
        }));
        assert_eq!(conversation_place("group", &authority), "established");
    }

    #[test]
    fn ordinary_alerts_wait_for_an_accepted_test_or_an_explicit_override() {
        let known = [KnownCredential {
            id: "cred-sender-aaaaaaaaaaaaaaaa".into(),
            project_id: "orders".into(),
            purpose: "nostr_sender".into(),
            usable: true,
        }];
        let created = create_project(
            blank_layer().as_str(),
            "orders",
            "Orders",
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let with_sender = set_project_sender(
            &created,
            "orders",
            "cred-sender-aaaaaaaaaaaaaaaa",
            &known,
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let added = add_monitor(
            &with_sender,
            draft("orders-api", "https://1.1.1.1/health"),
            &index(),
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let routed = set_route(
            &added,
            "orders",
            RouteDraft {
                recipient: "cd".repeat(32).as_str(),
                conversation: "direct",
                group_name: "",
                webhook_url: "",
                email_credential: "",
                email_recipients: &[],
                telegram_credential: "",
                telegram_chat: "",
            },
            &index(),
            &known,
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let joined = observe_authority(&json!({
            "binding": "authenticated",
            "conversationReady": true,
            "canonicalMembership": true,
            "configuredConversationMode": "direct",
            "recipientTokenReady": true,
            "welcomeAccepted": true,
        }));
        let before = onboarding(&routed, "orders", &known, Runtime::Native, joined);
        assert_eq!(before["alerts"], "ready");
        assert_eq!(before["conversationAuthority"], "established");
        assert_eq!(before["monitoring"], "paused");
        assert_eq!(
            release_decision(&before, None, None, "", None),
            Err("test_not_accepted")
        );
        assert_eq!(
            release_decision(&before, None, None, "", Some("enable anyway")),
            Err("test_not_accepted")
        );
        assert_eq!(
            release_decision(&before, None, None, "", Some(ENABLE_WITHOUT_ACCEPTED_TEST)),
            Ok("override")
        );
        let bound = bind_test(
            &routed,
            "orders",
            "alt_0123456789abcdef0123456789abcdef",
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let changed = set_route(
            &bound,
            "orders",
            RouteDraft {
                recipient: "ef".repeat(32).as_str(),
                conversation: "direct",
                group_name: "",
                webhook_url: "",
                email_credential: "",
                email_recipients: &[],
                telegram_credential: "",
                telegram_chat: "",
            },
            &index(),
            &known,
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let cleared = onboarding(&changed, "orders", &known, Runtime::Native, joined);
        assert_eq!(cleared["testAlertId"], "");
        let rebound = bind_test(
            &changed,
            "orders",
            "alt_0123456789abcdef0123456789abcdef",
            Runtime::Native,
            OperatorTrust::Trusted,
        )
        .unwrap();
        let ready = onboarding(&rebound, "orders", &known, Runtime::Native, joined);
        assert_eq!(
            release_decision(
                &ready,
                Some("relay_accepted"),
                Some("pending"),
                "relay_accepted",
                None
            ),
            Err("test_not_accepted")
        );
        assert_eq!(
            release_decision(
                &ready,
                Some("relay_accepted"),
                Some("relay_accepted"),
                "relay_accepted",
                None
            ),
            Ok("accepted-test")
        );
        let mut evidenced = ready.clone();
        with_test_evidence(
            &mut evidenced,
            Some("relay_accepted"),
            Some("relay_accepted"),
            "relay_accepted",
        );
        assert_eq!(evidenced["test"]["phone"], "not_observed");
        assert_eq!(evidenced["test"]["relay"], "accepted");
        assert_eq!(evidenced["test"]["push"], "accepted");
    }

    #[test]
    fn installation_view_reports_sources_and_hides_secrets() {
        let view = installation_view(true, false, "", "native", &|key| {
            if key == "OPERATOR_TOKEN" {
                "super-secret-token".into()
            } else if key == "CHECK_TIMEOUT_MS" {
                "8000".into()
            } else {
                String::new()
            }
        });
        let text = view.to_string();
        assert!(!text.contains("super-secret-token"));
        assert_eq!(view["runtime"], "native");
        assert_eq!(view["retention"]["failedAlertDays"], 30);
        let settings = view["settings"].as_array().unwrap();
        let token = settings
            .iter()
            .find(|row| row["name"] == "OPERATOR_TOKEN")
            .unwrap();
        assert_eq!(token["value"], "set");
        let timeout = settings
            .iter()
            .find(|row| row["name"] == "CHECK_TIMEOUT_MS")
            .unwrap();
        assert_eq!(timeout["value"], "8000");
        assert_eq!(timeout["source"], "environment");
    }

    #[test]
    fn native_push_uncertainty_reads_as_accepted_when_delivery_settled() {
        assert_eq!(
            acceptance_word(Some("unobservable"), "relay_accepted"),
            "accepted"
        );
        assert_eq!(
            acceptance_word(Some("push_unobservable"), "relay_accepted"),
            "accepted"
        );
        assert_eq!(acceptance_word(Some("unobservable"), "retrying"), "waiting");
        assert_eq!(
            push_test_acceptance_word(Some("relay_accepted"), Some("unobservable"), "retrying"),
            "accepted"
        );
    }

    #[test]
    fn effective_routes_see_an_environment_recipient_the_catalog_does_not_store() {
        let get = |key: &str| match key {
            "PROJECT_RECIPIENTS" => r#"{"orders":"npub1envrecipientonlyxxxxxxxxxxxx"}"#.to_string(),
            "SFS_BOT_NSEC" | "ORDERS_BOT_NSEC" => "nsec-not-returned".into(),
            "ENABLE_MARMOT" => "true".into(),
            _ => String::new(),
        };
        let view = effective_alert_routes(&get, "orders", "", false);
        assert_eq!(view["recipient"]["configured"], true);
        assert_eq!(view["recipient"]["source"], "environment");
        assert_eq!(view["recipient"]["editable"], false);
        let text = view.to_string();
        assert!(!text.contains("nsec"));
        assert!(!text.contains("npub1envrecipientonlyxxxxxxxxxxxx"));
        let catalog = effective_alert_routes(&get, "orders", "npub1catalogrecipient", true);
        assert_eq!(catalog["recipient"]["source"], "merged");
        assert_eq!(catalog["sender"]["configured"], true);
    }
}
