//! What an answer from the Marmot sender means for a delivery. Nothing here
//! calls the sender or writes a log line.

use serde_json::Value;
use watchdog_core::marmot_failure::{Admission, Code, Failure, Stage};
use watchdog_engine::{ApiResponse, DeliveryOutcome};
use watchdog_store::OutboxRow;

pub(crate) enum MarmotCall {
    Response(u16, Value),
    Timeout,
    Invocation,
    Request,
    Malformed(Option<u16>),
}

impl MarmotCall {
    pub(crate) fn failure(&self, project: &str, operation: Option<&str>) -> Failure {
        let (code, stage, status) = match self {
            Self::Response(status, value) => {
                return Failure::from_response(*status, value, project, operation)
            }
            Self::Timeout => (Code::RuntimeDeadlineExceeded, Stage::Invoke, None),
            Self::Invocation => (Code::InvocationFailed, Stage::Invoke, None),
            Self::Request => (Code::InvalidRequest, Stage::Request, None),
            Self::Malformed(status) => {
                (Code::InvalidResponseContract, Stage::ReadResponse, *status)
            }
        };
        let mut failure = Failure::new(
            code,
            stage,
            code != Code::InvalidRequest,
            Admission::Unknown,
        );
        failure.http_status = status;
        failure
    }
}

pub(crate) fn marmot_unavailable(error: &str) -> DeliveryOutcome {
    DeliveryOutcome {
        accepted: false,
        terminal: true,
        hold_attempt: false,
        error: Some(error.to_string()),
        accepted_relays: Vec::new(),
        failed_relays: Vec::new(),
        message_phase: None,
        push_phase: None,
        message_event_id: None,
        push_envelope: None,
        operation: None,
    }
}

pub(crate) fn marmot_hold(error: &str) -> DeliveryOutcome {
    DeliveryOutcome {
        accepted: false,
        terminal: false,
        hold_attempt: true,
        error: Some(error.to_string()),
        accepted_relays: Vec::new(),
        failed_relays: Vec::new(),
        message_phase: Some("completion_unknown".to_owned()),
        push_phase: None,
        message_event_id: None,
        push_envelope: None,
        operation: None,
    }
}

/// A refusal only describes this request. Earlier attempts may have been
/// admitted, so the row is held for the reconciliation window to settle.
fn held(failure: Failure) -> (DeliveryOutcome, Option<Failure>) {
    (marmot_hold(&failure.stored()), Some(failure))
}

/// Reads one answer from the Marmot sender for `operation_id`. The second
/// value is a failure the caller should log.
pub(crate) fn sender_outcome(
    status: u16,
    value: &Value,
    project: &str,
    operation_id: &str,
) -> (DeliveryOutcome, Option<Failure>) {
    if !(200..300).contains(&status) || value["ok"] != true {
        return held(Failure::from_response(
            status,
            value,
            project,
            Some(operation_id),
        ));
    }
    let mut operation = watchdog_core::delivery::operation_from_transport(
        value,
        watchdog_core::delivery::TransportOrigin::CloudflareObject,
    );
    operation.error = operation
        .error
        .filter(|error| matches!(error.as_str(), "publication_timeout" | "push_unobservable"));
    if !watchdog_core::delivery::transport_identity_matches(&operation, project, operation_id)
        || (operation.message.is_none() && value["admission"] != "absent")
    {
        let failure = Failure::new(
            Code::InvalidResponseContract,
            Stage::ReadResponse,
            true,
            Admission::Unknown,
        )
        .with_status(status);
        return held(failure);
    }
    let accepted = operation.message == Some(watchdog_core::delivery::MessageState::RelayAccepted);
    let settled = operation.disposition == watchdog_core::delivery::OperationDisposition::Settled;
    let mut reported = None;
    if let Ok(failure) = serde_json::from_value::<Failure>(value["failure"].clone()) {
        if failure.admission == Admission::Admitted && failure.http_status.is_none() {
            let failure = failure.with_status(status);
            operation.error = Some(failure.stored());
            reported = Some(failure);
        }
    }
    let outcome = DeliveryOutcome {
        accepted,
        terminal: settled && !accepted,
        hold_attempt: !settled,
        error: operation.error.clone(),
        accepted_relays: Vec::new(),
        failed_relays: Vec::new(),
        message_phase: operation
            .message
            .map(watchdog_core::delivery::MessageState::as_str)
            .map(str::to_string),
        push_phase: operation
            .push
            .map(watchdog_core::delivery::PushState::as_str)
            .map(str::to_string),
        message_event_id: operation.message_event_id.clone(),
        push_envelope: None,
        operation: Some(operation),
    };
    (outcome, reported)
}

pub(crate) fn marmot_delivery_body(
    row: &OutboxRow,
    admitted: bool,
    sender: &str,
    recipient: &str,
) -> String {
    let mut body = serde_json::json!({
        "op": watchdog_core::delivery::marmot_transport_op(admitted),
        "operationId": row.id,
        "projectId": row.project_id,
        "senderPubkey": sender,
        "recipient": recipient,
        "publish": true
    });
    if !admitted {
        body["text"] = serde_json::json!(row.payload_text);
    }
    body.to_string()
}

pub(crate) fn onboard_note(mut response: ApiResponse, error: &str, connected: bool) -> ApiResponse {
    if let Some(object) = response.body.as_object_mut() {
        object.insert("status".to_string(), serde_json::json!("unavailable"));
        object.insert("connected".to_string(), serde_json::json!(connected));
        object.insert("error".to_string(), serde_json::json!(error));
        object.insert(
            "note".to_string(),
            serde_json::json!(
                "The operation id is stored. The Marmot transport did not establish the conversation."
            ),
        );
    }
    response
}

pub(crate) struct RosterCommand<'a> {
    pub action: &'a str,
    pub mode: &'a str,
    pub project: &'a str,
    pub operation: &'a str,
    pub roster: &'a [String],
    pub name: &'a str,
    pub relays: &'a [String],
    pub sender: &'a str,
}

/// The durable-object command for one roster transition. Device packages stay
/// with the authority: this request does not carry a sender secret or a welcome.
pub(crate) fn roster_transition_request(command: RosterCommand<'_>) -> Result<Value, &'static str> {
    if command.mode != "group" {
        return Err("direct_conversation_roster_fixed");
    }
    if !roster_operation_id(command.operation) {
        return Err("roster_transition_id_invalid");
    }
    if command.sender.len() != 64 || !command.sender.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("sender_key_invalid");
    }
    let op = match command.action {
        "prepare" => "roster_prepare",
        "test" => "roster_test",
        "commit" => "roster_commit",
        "cancel" => "roster_cancel",
        _ => return Err("invalid_roster_action"),
    };
    let mut body = serde_json::json!({
        "op": op,
        "projectId": command.project,
        "operationId": command.operation,
        "senderPubkey": command.sender.to_ascii_lowercase(),
    });
    if command.action == "prepare" {
        let canonical = watchdog_core::group_auth::canonical_roster(command.roster)?;
        let label = if command.name.is_empty() {
            "watchdog"
        } else {
            command.name
        };
        body["roster"] = serde_json::json!(canonical);
        body["name"] = serde_json::json!(label);
        body["relays"] = serde_json::json!(command.relays);
    }
    Ok(body)
}

/// Fields the dashboard may show. Welcomes, secrets, and message bodies stay out.
pub(crate) fn roster_transition_view(
    action: &str,
    operation: &str,
    value: &Value,
) -> Result<Value, &'static str> {
    if value.get("ok") != Some(&Value::Bool(true)) {
        return Err("roster_transition_failed");
    }
    let reported = value
        .get("operationId")
        .and_then(Value::as_str)
        .unwrap_or("");
    if reported != operation && reported != format!("roster-test:{operation}") {
        return Err("operation_identity_mismatch");
    }
    let phase = match value.get("phase").and_then(Value::as_str) {
        Some("pending") => "pending",
        Some("committed") => "committed",
        Some("cancelled") => "cancelled",
        _ => match action {
            "prepare" => "pending",
            "test" => "qualified",
            "commit" => "committed",
            "cancel" => "cancelled",
            _ => return Err("invalid_roster_action"),
        },
    };
    let target = value
        .get("targetGroup")
        .and_then(Value::as_str)
        .or_else(|| value.get("groupIdHex").and_then(Value::as_str))
        .unwrap_or("");
    if !target.is_empty() && !roster_group_token(target) {
        return Err("operation_identity_mismatch");
    }
    Ok(serde_json::json!({
        "ok": true,
        "operationId": operation,
        "phase": phase,
        "targetGroup": target,
        "targetRoster": roster_hex_list(value.get("targetRoster").or_else(|| value.get("recipients"))),
        "membershipGeneration": value.get("membershipGeneration").and_then(Value::as_u64),
        "removalRevokesDecryptedMessages": false,
    }))
}

fn roster_operation_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

fn roster_group_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn roster_hex_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|item| {
                    item.len() == 64 && item.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .map(|item| item.to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
