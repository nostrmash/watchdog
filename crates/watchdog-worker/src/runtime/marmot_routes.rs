//! Operator routes that inspect, migrate and onboard Marmot conversations.

use serde_json::Value;
use watchdog_core::domain::Destination;
use watchdog_core::marmot_failure::Code;
use watchdog_engine::ApiResponse;
use worker::{Response, Result};

use crate::d1_store::D1Store;

use super::marmot_client::{post_marmot, post_marmot_activation, MarmotCall};
use super::notifier::WorkerNotifier;
use super::now_ms;
use crate::logic::marmot::onboard_note;

pub(super) async fn persistence_activation(
    req: &mut worker::Request,
    notifier: &WorkerNotifier,
) -> Result<Response> {
    use futures_util::StreamExt;

    let Some(approval) = req.headers().get("x-watchdog-persistence-authorization")? else {
        return Response::error("activation_authorization_required", 403);
    };
    if approval.len() > 256 {
        return Response::error("invalid_activation_authorization", 403);
    }
    let stream = req.stream()?;
    futures_util::pin_mut!(stream);
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if body.len().saturating_add(chunk.len()) > 4_096 {
            return Response::error("activation_request_too_large", 413);
        }
        body.extend_from_slice(&chunk);
    }
    let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
        return Response::error("invalid_activation_request", 400);
    };
    let project = payload["project"].as_str().unwrap_or_default();
    if notifier.marmot_identity(project).is_err() {
        return Response::error("invalid_project", 400);
    }
    let Some(url) = watchdog_core::delivery::marmot_sender_url(project) else {
        return Response::error("invalid_project", 400);
    };
    let (Some(namespace), Some(token)) = (&notifier.marmot, notifier.marmot_token()) else {
        return Response::error("marmot_engine_unavailable", 503);
    };
    let url = url.replacen("/marmot?", "/marmot/persistence-activation?", 1);
    match post_marmot_activation(
        namespace,
        token,
        &url,
        payload.to_string(),
        notifier.timeout_ms,
        &approval,
    )
    .await
    {
        MarmotCall::Response(status, value) => Ok(Response::from_json(&value)?.with_status(status)),
        _ => Response::error("activation_result_unavailable_recheck_authority", 503),
    }
}

pub(super) async fn inspect_marmot_operation(
    store: &D1Store<'_>,
    notifier: &WorkerNotifier,
    id: &str,
) -> Result<Response> {
    let row = match store.read_alert(id).await {
        Ok(Some(row)) if row.destination == Destination::Marmot => row,
        Ok(_) => return Response::error("not_found", 404),
        Err(_) => return Response::error("outbox_unavailable", 503),
    };
    let project = row.project_id.as_str();
    let operation = row.operation_id.as_deref().unwrap_or(&row.id);
    let Some(url) = watchdog_core::delivery::marmot_sender_url(project) else {
        return Response::error("invalid_project", 400);
    };
    let (Some(namespace), Some(token)) = (&notifier.marmot, notifier.marmot_token()) else {
        return Response::error("marmot_engine_unavailable", 503);
    };
    let (_, sender, _) = match notifier.marmot_identity(project) {
        Ok(identity) => identity,
        Err(error) => return Response::error(error, 503),
    };
    let command = serde_json::json!({
        "op": "inspect_operation", "projectId": project, "operationId": operation, "senderPubkey": sender,
    });
    let call = post_marmot(
        namespace,
        token,
        &url,
        command.to_string(),
        notifier.timeout_ms,
    )
    .await;
    if let MarmotCall::Response(200, value) = &call {
        if value["ok"] == true && value["projectId"] == project && value["operationId"] == operation
        {
            let mut evidence = serde_json::Map::new();
            for key in [
                "projectId",
                "operationId",
                "admission",
                "conversationId",
                "messageEventId",
                "pushEventId",
                "messageState",
                "pushState",
                "messageAttempts",
                "messagePublicationAttempts",
                "pushPublicationAttempts",
                "disposition",
                "checkedAt",
                "startedAtMs",
                "updatedAtMs",
            ] {
                if let Some(item) = value
                    .get(key)
                    .filter(|item| item.is_number() || item.is_string())
                {
                    evidence.insert(key.to_owned(), item.clone());
                }
            }
            return Response::from_json(&evidence);
        }
    }
    let failure = call.failure(project, Some(operation));
    Ok(Response::from_json(&serde_json::json!({
        "projectId": project, "operationId": operation, "failure": failure
    }))?
    .with_status(503))
}

pub(super) async fn cloudflare_migrate(
    notifier: &WorkerNotifier,
    request: &Value,
) -> Result<Response> {
    let Some(op) = request["migration"]
        .as_str()
        .and_then(|action| match action {
            "prepare" => Some("migrate_prepare"),
            "test" => Some("migrate_test"),
            "commit" => Some("migrate_commit"),
            "cancel" => Some("migrate_cancel"),
            _ => None,
        })
    else {
        return Response::error("invalid_migration_action", 400);
    };
    let project = request["projectId"].as_str().unwrap_or_default();
    let operation = request["operationId"].as_str().unwrap_or_default();
    if operation.is_empty()
        || operation.len() > 96
        || !operation
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_:".contains(&byte))
    {
        return Response::error("invalid_migration_operation_id", 400);
    }
    let Some(url) = watchdog_core::delivery::marmot_sender_url(project) else {
        return Response::error("invalid_project", 400);
    };
    let conversation = match notifier.conversation_config(project) {
        Ok(config) => config,
        Err(error) => return Response::error(error, 400),
    };
    let (Some(namespace), Some(token)) = (&notifier.marmot, notifier.marmot_token()) else {
        return Response::error("marmot_engine_unavailable", 503);
    };
    let (_, sender, recipient) = match notifier.marmot_identity(project) {
        Ok(identity) => identity,
        Err(error) => return Response::error(error, 400),
    };
    let command = serde_json::json!({
        "op": op, "projectId": project, "operationId": operation,
        "senderPubkey": sender, "recipient": recipient, "conversation": conversation, "publish": op == "migrate_test",
    });
    let outcome = post_marmot(
        namespace,
        token,
        &url,
        command.to_string(),
        notifier.timeout_ms,
    )
    .await;
    if let MarmotCall::Response(200, value) = &outcome {
        if value["ok"] == true {
            return Response::from_json(value);
        }
    }
    let status = match outcome {
        MarmotCall::Response(400, _) => 409,
        MarmotCall::Timeout => 504,
        _ => 503,
    };
    let mut failure = outcome.failure(project, Some(operation));
    if op == "migrate_test" && failure.code == Code::AuthorityHttpError {
        failure = outcome.failure(project, Some(&format!("migration-test:{operation}")));
    }
    Ok(Response::from_json(&serde_json::json!({
        "projectId": project, "operationId": operation, "failure": failure
    }))?
    .with_status(status))
}

pub(super) async fn cloudflare_roster(
    notifier: &WorkerNotifier,
    request: &Value,
) -> Result<Response> {
    let action = request
        .get("rosterTransition")
        .and_then(Value::as_str)
        .unwrap_or("");
    let project = request
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let operation = request
        .get("operationId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let conversation = match notifier.conversation_config(project) {
        Ok(config) => config,
        Err(error) => return roster_error(error, 409),
    };
    let mode = match conversation.mode {
        watchdog_core::marmot_conversation::MarmotConversationMode::Group => "group",
        watchdog_core::marmot_conversation::MarmotConversationMode::Direct => "direct",
    };
    let relays = notifier
        .vars
        .get("MARMOT_BOOTSTRAP_RELAYS")
        .filter(|value| !value.trim().is_empty())
        .or_else(|| notifier.vars.get("BOOTSTRAP_RELAYS"))
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut roster = Vec::new();
    if let Some(items) = request.get("roster").and_then(Value::as_array) {
        for item in items {
            let Some(text) = item.as_str() else {
                return roster_error("recipient_invalid", 409);
            };
            match watchdog_notify::recipient_pubkey(text) {
                Ok(account) => roster.push(account),
                Err(_) => return roster_error("recipient_invalid", 409),
            }
        }
    }
    let (_, sender, _) = match notifier.marmot_identity(project) {
        Ok(identity) => identity,
        Err(error) => return roster_error(error, 409),
    };
    let command =
        match crate::logic::marmot::roster_transition_request(crate::logic::marmot::RosterCommand {
            action,
            mode,
            project,
            operation,
            roster: &roster,
            name: &conversation.name,
            relays: &relays,
            sender: &sender,
        }) {
            Ok(command) => command,
            Err(error) => return roster_error(error, 409),
        };
    let Some(url) = watchdog_core::delivery::marmot_sender_url(project) else {
        return roster_error("invalid_project", 400);
    };
    let (Some(namespace), Some(token)) = (&notifier.marmot, notifier.marmot_token()) else {
        return roster_error("marmot_engine_unavailable", 503);
    };
    let outcome = post_marmot(
        namespace,
        token,
        &url,
        command.to_string(),
        notifier.timeout_ms,
    )
    .await;
    if let MarmotCall::Response(status, value) = &outcome {
        if (200..300).contains(status) {
            return match crate::logic::marmot::roster_transition_view(action, operation, value) {
                Ok(view) => Response::from_json(&view),
                Err(error) => roster_error(error, 409),
            };
        }
    }
    roster_error("roster_transition_failed", 503)
}

fn roster_error(error: &str, status: u16) -> Result<Response> {
    let code = if !error.is_empty()
        && error.len() <= 64
        && error
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        error
    } else {
        "roster_transition_failed"
    };
    Ok(Response::from_json(&serde_json::json!({"error": code}))?.with_status(status))
}

pub(super) async fn cloudflare_onboard(
    store: &D1Store<'_>,
    notifier: &WorkerNotifier,
    body: &[u8],
    mut response: ApiResponse,
) -> ApiResponse {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return response;
    };
    let project = value.get("projectId").and_then(Value::as_str).unwrap_or("");
    let operation = value
        .get("operationId")
        .or_else(|| value.get("idempotencyKey"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let replace = value
        .get("replace")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let Some(namespace) = &notifier.marmot else {
        return onboard_note(response, "marmot_engine_unavailable", false);
    };
    let Some(token) = notifier
        .vars
        .get("MARMOT_OPERATOR_TOKEN")
        .filter(|token| !token.is_empty())
    else {
        return onboard_note(response, "marmot_unauthorized", false);
    };
    let Some(url) = watchdog_core::delivery::marmot_sender_url(project) else {
        return onboard_note(response, "invalid_project", false);
    };
    let (secret, expected_account, recipient) = match notifier.marmot_identity(project) {
        Ok(identity) => identity,
        Err(error) => return onboard_note(response, error, false),
    };
    let conversation = match notifier.conversation_config(project) {
        Ok(conversation) => conversation,
        Err(error) => return onboard_note(response, error, false),
    };
    let extras = match notifier.marmot_accounts(project) {
        Ok(accounts) => accounts.into_iter().skip(1).collect::<Vec<_>>(),
        Err(error) => return onboard_note(response, error, false),
    };
    let relays: Vec<&str> = notifier
        .vars
        .get("MARMOT_BOOTSTRAP_RELAYS")
        .filter(|value| !value.trim().is_empty())
        .or_else(|| notifier.vars.get("BOOTSTRAP_RELAYS"))
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let command = serde_json::json!({
        "op": "onboard",
        "operationId": operation,
        "projectId": project,
        "recipient": recipient,
        "extraRecipients": extras,
        "conversation": conversation,
        "replace": replace,
        "relays": relays,
        "senderSecretHex": secret
    });
    match post_marmot(
        namespace,
        token,
        &url,
        command.to_string(),
        notifier.timeout_ms,
    )
    .await
    {
        MarmotCall::Response(status, transport) if (200..300).contains(&status) => {
            if transport["ok"] != true
                || transport["operationId"].as_str() != Some(operation)
                || transport["projectId"].as_str() != Some(project)
                || transport["pubkey"].as_str() != Some(expected_account.as_str())
            {
                return onboard_note(response, "operation_identity_mismatch", false);
            }
            match store
                .complete_onboarding(project, operation, &expected_account, &recipient, now_ms())
                .await
            {
                Ok(true) => {}
                Ok(false) => return onboard_note(response, "onboarding_superseded", false),
                Err(_) => return onboard_note(response, "onboarding_persistence_failed", false),
            }
            if let Some(object) = response.body.as_object_mut() {
                object.insert("status".to_string(), serde_json::json!("accepted"));
                object.insert("connected".to_string(), serde_json::json!(true));
                object.insert(
                    "phase".to_string(),
                    transport
                        .get("messagePhase")
                        .cloned()
                        .unwrap_or(serde_json::json!("not_submitted")),
                );
                object.insert(
                    "reused".to_string(),
                    transport
                        .get("reused")
                        .cloned()
                        .unwrap_or(serde_json::json!(false)),
                );
                object.insert(
                    "accountPrefix".to_string(),
                    serde_json::json!(&expected_account[..8]),
                );
                object.insert(
                    "engineStatus".to_string(),
                    serde_json::json!("account_initialized"),
                );
                if let Some(onboarding) =
                    transport.get("onboarding").filter(|item| item.is_object())
                {
                    object.insert("onboarding".to_string(), onboarding.clone());
                }
                object.remove("dependency");
                object.insert(
                    "note".to_string(),
                    serde_json::json!(
                        "The Durable Object recorded this onboarding operation. A persisted group is not proof the recipient accepted the Welcome."
                    ),
                );
            }
            response
        }
        MarmotCall::Response(401, _) => onboard_note(response, "marmot_unauthorized", false),
        MarmotCall::Timeout => onboard_note(response, "marmot_timeout", false),
        MarmotCall::Malformed(_) => onboard_note(response, "marmot_response_invalid", false),
        MarmotCall::Invocation | MarmotCall::Request | MarmotCall::Response(_, _) => {
            onboard_note(response, "marmot_transport_error", false)
        }
    }
}
