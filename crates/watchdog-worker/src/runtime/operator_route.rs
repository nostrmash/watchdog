//! Operator catalog and credential routes on the Worker.
//!
//! Authorization matches the native routes: the operator token, never a
//! reader token. A trusted operator may monitor a public hostname. This
//! runtime cannot pin DNS, and a URL-string check does not prevent
//! rebinding. A hosted customer cannot use a hostname here. Secrets stay
//! sealed.

use std::collections::HashMap;

use serde_json::{json, Value};
use watchdog_core::catalog::{CatalogTrust, Runtime};
use watchdog_core::operator::{
    self, AuthorityObservation, BaseIndex, KnownCredential, OperatorTrust,
};
use watchdog_notify::{
    generate_dedicated_sender, generate_operational_token, import_dedicated_sender, public_key_hex,
};
use watchdog_store::{open_secret, seal_secret, StoreError};
use worker::{Env, Method, Request, Response, Result};

use crate::d1_store::{self, LoadedBook};

use super::api::operator_authorized;
use super::catalog_route::operator_token;
use super::http::read_limited;
use super::now_ms;

const BODY_LIMIT: usize = 16 * 1024;

pub(super) async fn handle(
    req: &mut Request,
    env: &Env,
    db: &worker::D1Database,
) -> Result<Response> {
    let authorization = req.headers().get("authorization").ok().flatten();
    if !operator_authorized(&authorization, &operator_token(env)) {
        return json_error("unauthorized", 401);
    }
    let action = match action_for(req) {
        Some(action) => action,
        None => return json_error("not_found", 404),
    };
    let url = req.url().map(|url| url.to_string()).unwrap_or_default();
    let mut request = if req.method() == Method::Get {
        if action == "onboarding" {
            json!({"project": query_value(&url, "project")})
        } else {
            Value::Null
        }
    } else {
        match read_limited(req, BODY_LIMIT).await {
            Ok(body) if body.is_empty() => Value::Null,
            Ok(body) => match serde_json::from_slice(&body) {
                Ok(value) => value,
                Err(_) => return json_error("invalid_operator_request", 400),
            },
            Err("payload_too_large") => return json_error("payload_too_large", 413),
            Err(_) => return json_error("invalid_operator_request", 400),
        }
    };
    if request.get("personalKey").is_some() || request.get("personalPrivateKey").is_some() {
        return json_error("personal_key_rejected", 400);
    }
    let Some(key) = seal_key(env) else {
        return json_error("seal_unconfigured", 409);
    };
    let mut loaded = match d1_store::load_book(db, &key).await {
        Ok(loaded) => loaded,
        Err(error) => return store_error(error),
    };
    let policy = super::process_policy(env);
    if let Some(error) = policy.route_block(action) {
        return json_error(error, 400);
    }
    let trust = if policy.hosted {
        OperatorTrust::Hosted
    } else {
        OperatorTrust::Trusted
    };
    if action == "bind-test" {
        let store = d1_store::D1Store::new(db);
        if let Err(error) = confirm_setup_test(&store, &request).await {
            return operator_error(&error);
        }
    }
    if action == "settings" {
        if request.get("checks") == Some(&json!(true)) && env_false(env, "WATCHDOG_ENABLED") {
            return json_error("checks_forced_off", 400);
        }
        if request.get("alerts") == Some(&json!(true)) && env_false(env, "ALERTS_ENABLED") {
            return json_error("alerts_forced_off", 400);
        }
    }
    let mut shown_key = None;
    if action == "monitor" || action == "monitor-edit" {
        match seal_monitor_secret(&mut loaded, &mut request) {
            Ok(key) => shown_key = key,
            Err(error) => return operator_error(&error),
        }
    }
    if action == "try" {
        return match try_check(env, &loaded, &request, trust).await {
            Ok(value) => Response::from_json(&value),
            Err(error) => operator_error(&error),
        };
    }
    if action == "resume" {
        let store = d1_store::D1Store::new(db);
        let notifier = super::authority_notifier(env, db).await;
        if let Err(error) = guard_resume(&loaded.book, &request, notifier.as_ref(), &store).await {
            return operator_error(&error);
        }
    }
    let outcome = dispatch(&mut loaded, action, &request, &key, trust, &policy);
    let mut value = match outcome {
        Ok(value) => value,
        Err(error) => return operator_error(&error),
    };
    if action == "settings-read" {
        let vars = super::process_vars(env);
        value = operator::installation_view(
            !env_false(env, "WATCHDOG_ENABLED"),
            !env_false(env, "ALERTS_ENABLED"),
            loaded.book.export_document().unwrap_or(""),
            "cloudflare",
            &|key| vars.get(key).cloned().unwrap_or_default(),
        );
    }
    if action == "onboarding" {
        let project = request.get("project").and_then(Value::as_str).unwrap_or("");
        let notifier = super::authority_notifier(env, db).await;
        let evidence = match &notifier {
            Some(notifier) => notifier.marmot_evidence(project).await,
            None => json!({"binding": "not_observed"}),
        };
        let observation = operator::observe_authority(&operator::evidence_from_helper(&evidence));
        value = onboarding(&loaded.book, &request, observation);
        let store = d1_store::D1Store::new(db);
        attach_test(&store, project, &mut value).await;
        attach_effective(env, &loaded, project, &mut value);
    }
    if !matches!(
        action,
        "catalog" | "revisions" | "credentials" | "onboarding" | "settings-read"
    ) {
        if let Err(error) = d1_store::commit_book(db, &key, &loaded).await {
            return store_error(error);
        }
    }
    if let Some(key) = shown_key {
        if let Some(object) = value.as_object_mut() {
            object.insert("heartbeatKey".into(), json!(key));
        }
    }
    Response::from_json(&value)
}

fn seal_monitor_secret(
    loaded: &mut LoadedBook,
    request: &mut Value,
) -> Result<Option<String>, String> {
    let Some(object) = request.as_object_mut() else {
        return Ok(None);
    };
    let secret = object
        .remove("secret")
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default();
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("http")
        .to_string();
    let project = object
        .get("project")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let existing = object
        .get("probeCredential")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut material = secret;
    let mut shown = None;
    if material.is_empty() && kind == "signed_heartbeat" && existing.is_empty() {
        let saved = loaded
            .book
            .export_document()
            .and_then(|document| serde_json::from_str::<Value>(document).ok())
            .and_then(|document| {
                document
                    .get("monitors")
                    .and_then(Value::as_array)
                    .and_then(|monitors| {
                        monitors.iter().find(|monitor| {
                            monitor.get("id").and_then(Value::as_str) == Some(id.as_str())
                        })
                    })
                    .and_then(|monitor| {
                        monitor
                            .get("probeCredential")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
            })
            .unwrap_or_default();
        if saved.is_empty() {
            let (_, token) = generate_operational_token()?;
            material = token.clone();
            shown = Some(token);
        } else {
            object.insert("probeCredential".into(), json!(saved));
            return Ok(None);
        }
    }
    if material.is_empty() {
        return Ok(None);
    }
    if material.starts_with("nsec1") || material.len() > 512 || material.len() < 8 {
        return Err("probe secret is invalid".into());
    }
    let digest = watchdog_core::crypto::sha256_hex(material.as_bytes());
    let mut entropy = [0u8; 32];
    for (index, byte) in entropy.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digest[index * 2..index * 2 + 2], 16).unwrap_or(0);
    }
    let credential =
        loaded
            .book
            .import_material(&project, "probe", &material, &entropy, now_ms())?;
    object.insert("probeCredential".into(), json!(credential));
    Ok(shown)
}

async fn try_check(
    env: &Env,
    loaded: &LoadedBook,
    request: &Value,
    trust: OperatorTrust,
) -> Result<Value, String> {
    let monitor = operator::draft_definition(request, Runtime::Cloudflare, trust)?;
    let vars = super::process_vars(env);
    let secrets = loaded.book.opened_secrets();
    let body = request.clone();
    let get = |key: &str| {
        if let Some(value) = operator::draft_lookup(&body, key) {
            if !value.is_empty() {
                return value;
            }
        }
        operator::resolve_setting(
            key,
            &|name| vars.get(name).cloned().unwrap_or_default(),
            &watchdog_core::catalog::overlay_map(),
            &secrets,
        )
    };
    let settings = watchdog_core::settings::load_settings(get);
    let result = watchdog_engine::try_probe(
        &monitor,
        &get,
        &settings,
        &super::http::WorkerHttp,
        now_ms(),
    )
    .await;
    Ok(json!({
        "status": result.status.as_str(),
        "summary": result.summary,
        "latencyMs": result.latency_ms,
        "errorClass": result.error_class,
        "recorded": false,
    }))
}

fn dispatch(
    loaded: &mut LoadedBook,
    action: &str,
    request: &Value,
    key: &[u8; 32],
    trust: OperatorTrust,
    policy: &watchdog_core::trust::RuntimePolicy,
) -> Result<Value, String> {
    match action {
        "settings-read" => Ok(json!({})),
        "catalog" => Ok(json!({
            "revision": loaded.book.active_id(),
            "document": loaded.book.export_document(),
        })),
        "revisions" => Ok(revisions(&loaded.book)),
        "credentials" => Ok(json!({"credentials": public_credentials(&loaded.book)})),
        "onboarding" => Ok(onboarding(
            &loaded.book,
            request,
            AuthorityObservation {
                join: "not_observed",
                recipient_token_ready: false,
                binding: "not_observed",
                canonical_membership: false,
                authority_mode: "unknown",
            },
        )),
        "generate" => generate(loaded, request),
        "import-credential" => import_credential(loaded, request),
        "rotate" => rotate(loaded, request),
        "revoke" => {
            let id = text(request, "id")?;
            loaded.book.revoke(id, now_ms())?;
            Ok(json!({"id": id, "usable": false}))
        }
        "delete" => {
            let id = text(request, "id")?;
            loaded.book.delete_credential(id, now_ms())?;
            Ok(json!({"id": id, "usable": false}))
        }
        "backup" => backup(loaded, key),
        "recover" => recover(loaded, key, request),
        _ => publish_change(loaded, action, request, trust, policy),
    }
}

fn publish_change(
    loaded: &mut LoadedBook,
    action: &str,
    request: &Value,
    trust: OperatorTrust,
    policy: &watchdog_core::trust::RuntimePolicy,
) -> Result<Value, String> {
    if let Some(error) = policy.route_block(action) {
        return Err(error.into());
    }
    let expected = expected_revision(request)?;
    let current = loaded.book.export_document().unwrap_or("").to_string();
    let document = operator::apply_change(
        action,
        &current,
        request,
        &base_index(),
        &known(&loaded.book),
        Runtime::Cloudflare,
        trust,
    )?;
    if document == current {
        return Ok(json!({"revision": loaded.book.active_id(), "unchanged": true}));
    }
    policy.admit_document(&document)?;
    let catalog_trust = if policy.hosted {
        CatalogTrust::Hosted {
            grants: &policy.issued,
        }
    } else {
        CatalogTrust::SelfHosted
    };
    let revision = loaded.book.publish(
        &document,
        expected,
        "operator",
        now_ms(),
        Runtime::Cloudflare,
        catalog_trust,
    )?;
    Ok(json!({"revision": revision}))
}

fn generate(loaded: &mut LoadedBook, request: &Value) -> Result<Value, String> {
    let project = text(request, "project")?;
    let purpose = request
        .get("purpose")
        .and_then(Value::as_str)
        .unwrap_or("nostr_sender");
    let operation = request.get("operationId").and_then(Value::as_str);
    if let Some(operation) = operation {
        if !operator::operation_id_ok(operation) {
            return Err("operation_identity_invalid".into());
        }
        if let Some(existing) = loaded.book.credential_for_operation(operation) {
            if existing.project_id != project || existing.purpose != purpose {
                return Err("operation_identity_mismatch".into());
            }
            return present_existing(loaded, request, &existing);
        }
    }
    let replace = request.get("replace").and_then(Value::as_bool) == Some(true);
    if !replace {
        if let Some(existing) = loaded.book.usable_project_credential(project, purpose) {
            if let Some(operation) = operation {
                loaded
                    .book
                    .bind_operation(operation, &existing.id, now_ms())?;
            }
            return present_existing(loaded, request, &existing);
        }
    }
    let (material, entropy, public_key) = if purpose == "nostr_sender" {
        let sender = generate_dedicated_sender()?;
        reject_recipient(&loaded.book, project, &sender.public_key)?;
        (sender.secret, sender.entropy, Some(sender.public_key))
    } else if matches!(purpose, "probe" | "email" | "telegram") {
        let (entropy, material) = generate_operational_token()?;
        (material, entropy, None)
    } else {
        return Err("credential purpose is invalid".into());
    };
    let id = if let Some(operation) = operation {
        loaded
            .book
            .import_operation(project, purpose, &material, &entropy, now_ms(), operation)?
    } else {
        loaded
            .book
            .import_material(project, purpose, &material, &entropy, now_ms())?
    };
    attach_sender(loaded, request, project, &id)?;
    drop(material);
    Ok(json!({
        "id": id,
        "projectId": project,
        "purpose": purpose,
        "publicKey": public_key,
        "usable": true,
        "reused": false,
        "revision": loaded.book.active_id(),
    }))
}

fn present_existing(
    loaded: &mut LoadedBook,
    request: &Value,
    existing: &watchdog_core::catalog_book::CredentialMeta,
) -> Result<Value, String> {
    if existing.usable {
        attach_sender(loaded, request, &existing.project_id, &existing.id)?;
    }
    let public_key = loaded
        .book
        .opened_secrets()
        .get(&existing.id)
        .and_then(|secret| {
            if existing.purpose == "nostr_sender" {
                public_key_hex(secret).ok()
            } else {
                None
            }
        });
    Ok(json!({
        "id": existing.id,
        "projectId": existing.project_id,
        "purpose": existing.purpose,
        "publicKey": public_key,
        "usable": existing.usable,
        "reused": true,
        "revision": loaded.book.active_id(),
    }))
}

fn import_credential(loaded: &mut LoadedBook, request: &Value) -> Result<Value, String> {
    let project = text(request, "project")?;
    let purpose = request
        .get("purpose")
        .and_then(Value::as_str)
        .unwrap_or("nostr_sender");
    let raw = text(request, "sender")?;
    let (material, entropy, public_key) = if purpose == "nostr_sender" {
        let sender = import_dedicated_sender(raw)?;
        reject_recipient(&loaded.book, project, &sender.public_key)?;
        (sender.secret, sender.entropy, Some(sender.public_key))
    } else if matches!(purpose, "probe" | "email" | "telegram") {
        if raw.starts_with("nsec1") {
            return Err("credential_purpose_mismatch".into());
        }
        let digest = watchdog_core::crypto::sha256_hex(raw.as_bytes());
        let mut entropy = [0u8; 32];
        for (index, byte) in entropy.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&digest[index * 2..index * 2 + 2], 16).unwrap_or(0);
        }
        (raw.to_string(), entropy, None)
    } else {
        return Err("credential purpose is invalid".into());
    };
    let id = loaded
        .book
        .import_material(project, purpose, &material, &entropy, now_ms())?;
    attach_sender(loaded, request, project, &id)?;
    drop(material);
    Ok(json!({
        "id": id,
        "projectId": project,
        "purpose": purpose,
        "publicKey": public_key,
        "revision": loaded.book.active_id(),
    }))
}

fn rotate(loaded: &mut LoadedBook, request: &Value) -> Result<Value, String> {
    let previous = text(request, "id")?;
    let meta = loaded.book.credential_meta();
    let row = meta
        .iter()
        .find(|row| row.id == previous && row.usable)
        .ok_or_else(|| "credential is not active".to_string())?;
    let purpose = row.purpose.clone();
    let project = row.project_id.clone();
    let (material, entropy, public_key) = if purpose == "nostr_sender" {
        let sender = generate_dedicated_sender()?;
        (sender.secret, sender.entropy, Some(sender.public_key))
    } else {
        let raw = text(request, "sender")?;
        if raw.starts_with("nsec1") {
            return Err("credential_purpose_mismatch".into());
        }
        let (entropy, _) = generate_operational_token()?;
        (raw.to_string(), entropy, None)
    };
    let id = loaded
        .book
        .rotate_material(previous, &material, &entropy, now_ms())?;
    drop(material);
    Ok(json!({
        "id": id,
        "previousId": previous,
        "projectId": project,
        "purpose": purpose,
        "publicKey": public_key,
    }))
}

fn backup(loaded: &mut LoadedBook, key: &[u8; 32]) -> Result<Value, String> {
    loaded.book.note_backup(now_ms());
    let rows = loaded.book.snapshot().credentials;
    let mut sealed = Vec::new();
    for row in rows {
        let (nonce, ciphertext) = if row.secret.is_empty() {
            (String::new(), String::new())
        } else {
            let (nonce, ciphertext) =
                seal_secret(key, &row.id, &row.secret).map_err(|_| "backup is invalid")?;
            (encode_hex(&nonce), encode_hex(&ciphertext))
        };
        sealed.push(json!({
            "id": row.id,
            "projectId": row.project_id,
            "nonce": nonce,
            "ciphertext": ciphertext,
            "usable": row.usable,
        }));
    }
    Ok(json!({
        "credentials": sealed,
        "audits": loaded.book.audits().iter().map(|row| json!({
            "operation": row.operation,
            "credentialId": row.credential_id,
            "previousCredentialId": row.previous_credential_id,
            "revisionId": row.revision_id,
            "at": row.at,
        })).collect::<Vec<_>>(),
    }))
}

fn recover(loaded: &mut LoadedBook, key: &[u8; 32], request: &Value) -> Result<Value, String> {
    let rows = request
        .get("credentials")
        .and_then(Value::as_array)
        .ok_or_else(|| "backup is invalid".to_string())?;
    let mut restored = Vec::new();
    for row in rows {
        let id = text(row, "id")?;
        let project = text(row, "projectId")?;
        let usable = row
            .get("usable")
            .and_then(Value::as_bool)
            .ok_or_else(|| "backup is invalid".to_string())?;
        let (purpose, material) = if usable {
            let nonce = decode_hex(text(row, "nonce")?)?;
            let ciphertext = decode_hex(text(row, "ciphertext")?)?;
            let secret =
                open_secret(key, id, &nonce, &ciphertext).map_err(|_| "backup is invalid")?;
            split_secret(&secret)
        } else {
            ("nostr_sender".to_string(), String::new())
        };
        loaded
            .book
            .recover_material(id, project, &purpose, &material, usable, now_ms())?;
        let usable_now = loaded
            .book
            .credential_meta()
            .into_iter()
            .any(|credential| credential.id == id && credential.usable);
        restored.push(json!({"id": id, "usable": usable_now}));
    }
    Ok(json!({"credentials": restored}))
}

fn attach_sender(
    loaded: &mut LoadedBook,
    request: &Value,
    project: &str,
    id: &str,
) -> Result<(), String> {
    if request.get("attach").and_then(Value::as_bool) != Some(true) {
        return Ok(());
    }
    let expected = expected_revision(request)?;
    let current = loaded.book.export_document().unwrap_or("").to_string();
    let document = operator::set_project_sender(
        &current,
        project,
        id,
        &known(&loaded.book),
        Runtime::Cloudflare,
        OperatorTrust::Trusted,
    )?;
    if document == current {
        return Ok(());
    }
    loaded.book.publish(
        &document,
        expected,
        "operator",
        now_ms(),
        Runtime::Cloudflare,
        CatalogTrust::SelfHosted,
    )?;
    Ok(())
}

fn onboarding(
    book: &watchdog_core::catalog_book::CatalogBook,
    request: &Value,
    observation: AuthorityObservation,
) -> Value {
    let project = request.get("project").and_then(Value::as_str).unwrap_or("");
    let document = book.export_document().unwrap_or("");
    let mut status = operator::onboarding(
        document,
        project,
        &known(book),
        Runtime::Cloudflare,
        observation,
    );
    if let Some(object) = status.as_object_mut() {
        object.insert("revision".into(), json!(book.active_id()));
    }
    status
}

fn attach_effective(env: &Env, loaded: &LoadedBook, project: &str, status: &mut Value) {
    let vars = super::process_vars(env);
    let secrets = loaded.book.opened_secrets();
    let get = |key: &str| {
        operator::resolve_setting(
            key,
            &|name| vars.get(name).cloned().unwrap_or_default(),
            &watchdog_core::catalog::overlay_map(),
            &secrets,
        )
    };
    operator::attach_effective_routes(status, &get, project);
}

async fn attach_test(store: &d1_store::D1Store<'_>, project: &str, status: &mut Value) {
    let alert_id = status
        .get("testAlertId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let row = setup_test_row(store, project, alert_id)
        .await
        .ok()
        .flatten();
    let (message, push, overall) = match &row {
        Some(row) => (
            row.message_state.as_deref(),
            row.push_state.as_deref(),
            row.state.as_str(),
        ),
        None => (None, None, ""),
    };
    operator::with_test_evidence(status, message, push, overall);
}

async fn setup_test_row(
    store: &d1_store::D1Store<'_>,
    project: &str,
    alert_id: &str,
) -> Result<Option<watchdog_store::OutboxRow>, String> {
    if alert_id.is_empty() {
        return Ok(None);
    }
    match store.read_alert(alert_id).await {
        Ok(Some(row))
            if operator::counts_as_setup_test(
                project,
                &row.project_id,
                &row.monitor_id,
                row.destination.as_str(),
                row.alert_class.as_str(),
            ) =>
        {
            Ok(Some(row))
        }
        Ok(_) => Ok(None),
        Err(_) => Err("outbox_unavailable".into()),
    }
}

async fn confirm_setup_test(store: &d1_store::D1Store<'_>, request: &Value) -> Result<(), String> {
    let project = request.get("project").and_then(Value::as_str).unwrap_or("");
    let alert_id = request.get("alertId").and_then(Value::as_str).unwrap_or("");
    match setup_test_row(store, project, alert_id).await? {
        Some(_) => Ok(()),
        None => Err("test_alert_missing".into()),
    }
}

async fn guard_resume(
    book: &watchdog_core::catalog_book::CatalogBook,
    request: &Value,
    notifier: Option<&super::notifier::WorkerNotifier>,
    store: &d1_store::D1Store<'_>,
) -> Result<(), String> {
    let id = request.get("id").and_then(Value::as_str).unwrap_or("");
    let document = book.export_document().unwrap_or("");
    let Some(project) = operator::operator_monitor_project(document, id) else {
        return Ok(());
    };
    let evidence = match notifier {
        Some(notifier) => notifier.marmot_evidence(&project).await,
        None => json!({"binding": "not_observed"}),
    };
    let observation = operator::observe_authority(&operator::evidence_from_helper(&evidence));
    let status = operator::onboarding(
        document,
        &project,
        &known(book),
        Runtime::Cloudflare,
        observation,
    );
    let alert_id = status
        .get("testAlertId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let row = setup_test_row(store, &project, &alert_id).await?;
    let (message, push, overall) = match &row {
        Some(row) => (
            row.message_state.clone(),
            row.push_state.clone(),
            row.state.as_str().to_string(),
        ),
        None => (None, None, String::new()),
    };
    operator::release_decision(
        &status,
        message.as_deref(),
        push.as_deref(),
        &overall,
        request
            .get("overrideAcknowledgement")
            .and_then(Value::as_str),
    )
    .map(|_| ())
    .map_err(str::to_string)
}

fn public_credentials(book: &watchdog_core::catalog_book::CatalogBook) -> Vec<Value> {
    let secrets = book.opened_secrets();
    book.credential_meta()
        .into_iter()
        .map(|row| {
            let public_key = secrets.get(&row.id).and_then(|secret| {
                if row.purpose == "nostr_sender" {
                    public_key_hex(secret).ok()
                } else {
                    None
                }
            });
            json!({
                "id": row.id,
                "projectId": row.project_id,
                "purpose": row.purpose,
                "usable": row.usable,
                "publicKey": public_key,
            })
        })
        .collect()
}

fn revisions(book: &watchdog_core::catalog_book::CatalogBook) -> Value {
    let rows: Vec<_> = book
        .snapshot()
        .revisions
        .into_iter()
        .map(|row| json!({"id": row.id, "hash": row.hash, "author": row.author, "at": row.at}))
        .collect();
    json!({"active": book.active_id(), "revisions": rows})
}

fn known(book: &watchdog_core::catalog_book::CatalogBook) -> Vec<KnownCredential> {
    book.credential_meta()
        .into_iter()
        .map(|row| KnownCredential {
            id: row.id,
            project_id: row.project_id,
            purpose: row.purpose,
            usable: row.usable,
        })
        .collect()
}

fn base_index() -> BaseIndex {
    BaseIndex {
        projects: watchdog_core::catalog::projects()
            .into_iter()
            .map(|project| project.id.to_string())
            .collect(),
        monitors: watchdog_core::catalog::monitors()
            .into_iter()
            .map(|monitor| (monitor.id.to_string(), monitor.enable_var.to_string()))
            .collect(),
    }
}

fn reject_recipient(
    book: &watchdog_core::catalog_book::CatalogBook,
    project: &str,
    public_key: &str,
) -> Result<(), String> {
    let Some(document) = book.export_document() else {
        return Ok(());
    };
    let Ok(value) = serde_json::from_str::<Value>(document) else {
        return Ok(());
    };
    let recipient = value
        .get("routes")
        .and_then(|routes| routes.get(project))
        .and_then(|route| route.get("recipient"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !recipient.is_empty() && recipient.eq_ignore_ascii_case(public_key) {
        return Err("recipient_key_rejected".into());
    }
    Ok(())
}

fn split_secret(secret: &str) -> (String, String) {
    match secret.split_once('\u{1e}') {
        Some((purpose, material)) => (purpose.to_string(), material.to_string()),
        None => ("nostr_sender".to_string(), secret.to_string()),
    }
}

fn action_for(req: &Request) -> Option<&'static str> {
    let path = req.path();
    let onboarding = path.starts_with("/v1/operator/onboarding");
    match (
        req.method(),
        if onboarding {
            "/v1/operator/onboarding"
        } else {
            path.as_str()
        },
    ) {
        (Method::Post, "/v1/operator/projects") => Some("project"),
        (Method::Post, "/v1/operator/monitors") => Some("monitor"),
        (Method::Post, "/v1/operator/monitors/try") => Some("try"),
        (Method::Post, "/v1/operator/monitors/edit") => Some("monitor-edit"),
        (Method::Post, "/v1/operator/monitors/pause") => Some("pause"),
        (Method::Post, "/v1/operator/monitors/resume") => Some("resume"),
        (Method::Post, "/v1/operator/monitors/remove") => Some("remove"),
        (Method::Post, "/v1/operator/routes") => Some("route"),
        (Method::Post, "/v1/operator/setup/test") => Some("bind-test"),
        (Method::Post, "/v1/operator/catalog/import") => Some("import"),
        (Method::Get, "/v1/operator/catalog") => Some("catalog"),
        (Method::Get, "/v1/operator/revisions") => Some("revisions"),
        (Method::Get, "/v1/operator/credentials") => Some("credentials"),
        (Method::Post, "/v1/operator/credentials/generate") => Some("generate"),
        (Method::Post, "/v1/operator/credentials/import") => Some("import-credential"),
        (Method::Post, "/v1/operator/credentials/rotate") => Some("rotate"),
        (Method::Post, "/v1/operator/credentials/revoke") => Some("revoke"),
        (Method::Post, "/v1/operator/credentials/delete") => Some("delete"),
        (Method::Post, "/v1/operator/credentials/backup") => Some("backup"),
        (Method::Post, "/v1/operator/credentials/recover") => Some("recover"),
        (Method::Get, "/v1/operator/onboarding") => Some("onboarding"),
        (Method::Get, "/v1/operator/settings") => Some("settings-read"),
        (Method::Post, "/v1/operator/settings") => Some("settings"),
        (Method::Post, "/v1/operator/projects/rename") => Some("rename-project"),
        (Method::Post, "/v1/operator/projects/remove") => Some("remove-project"),
        _ => None,
    }
}

fn env_false(env: &Env, key: &str) -> bool {
    env.var(key)
        .ok()
        .is_some_and(|value| value.to_string() == "false")
}

fn query_value(path: &str, key: &str) -> String {
    let Some((_, query)) = path.split_once('?') else {
        return String::new();
    };
    let prefix = format!("{key}=");
    query
        .split('&')
        .find_map(|part| part.strip_prefix(&prefix))
        .unwrap_or("")
        .to_string()
}

pub(super) fn seal_key(env: &Env) -> Option<[u8; 32]> {
    let raw = if let Ok(secret) = env.secret("CATALOG_SEAL_KEY") {
        secret.to_string()
    } else if let Ok(value) = env.var("CATALOG_SEAL_KEY") {
        value.to_string()
    } else {
        return None;
    };
    if raw.len() != 64 {
        return None;
    }
    let mut key = [0u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&raw[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(key)
}

pub(super) async fn opened_secrets(env: &Env, db: &worker::D1Database) -> HashMap<String, String> {
    let Some(key) = seal_key(env) else {
        return HashMap::new();
    };
    match d1_store::load_book(db, &key).await {
        Ok(loaded) => loaded.book.opened_secrets(),
        Err(_) => HashMap::new(),
    }
}

fn expected_revision(body: &Value) -> Result<Option<u64>, String> {
    match body.get("expectedRevision") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number
            .as_u64()
            .map(Some)
            .ok_or_else(|| "invalid_catalog_revision".to_string()),
        Some(_) => Err("invalid_catalog_revision".into()),
    }
}

fn text<'a>(body: &'a Value, key: &str) -> Result<&'a str, String> {
    body.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{key} is invalid"))
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    if !value.len().is_multiple_of(2) {
        return Err("backup is invalid".into());
    }
    let mut out = Vec::with_capacity(value.len() / 2);
    for index in (0..value.len()).step_by(2) {
        out.push(
            u8::from_str_radix(&value[index..index + 2], 16).map_err(|_| "backup is invalid")?,
        );
    }
    Ok(out)
}

fn json_error(error: &str, status: u16) -> Result<Response> {
    Ok(Response::from_json(&json!({"error": error}))?.with_status(status))
}

fn operator_error(error: &str) -> Result<Response> {
    let status = if error.contains("conflict") || error == "catalog_managed_as_document" {
        409
    } else if error.contains("unknown catalog revision") || error.contains("unknown credential") {
        404
    } else {
        400
    };
    json_error(error, status)
}

fn store_error(error: StoreError) -> Result<Response> {
    let status = if matches!(error, StoreError::Poison) {
        503
    } else {
        400
    };
    json_error(&error.to_string(), status)
}
