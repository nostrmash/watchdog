//! Purpose-bound operator surface. Synthetic fault injection remains on the
//! independent loopback routes.
use super::*;

#[derive(Clone)]
pub(super) struct Activation {
    pub(super) token: String,
    project: String,
    budget: u64,
    may_stage_or_promote: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RequestBody {
    project: String,
    account_hex: String,
    expected_generation: u64,
    expected_revision: u64,
    source: String,
    target: String,
    action: String,
    approval_id: String,
}

impl Activation {
    pub(super) fn load(env: &Env) -> Option<Self> {
        let token = env
            .secret("MARMOT_PERSISTENCE_ACTIVATION_TOKEN")
            .ok()?
            .to_string();
        let project = env
            .var("MARMOT_PERSISTENCE_ACTIVATION_PROJECT")
            .ok()?
            .to_string();
        let budget = env
            .var("MARMOT_PERSISTENCE_ACTIVATION_BUDGET_BYTES")
            .ok()?
            .to_string()
            .parse::<u64>()
            .ok()?;
        let may_stage_or_promote = env.var("MARMOT_PERSISTENCE_ACTIVATION_WRITE")
            .ok().is_some_and(|flag| flag.to_string() == "1");
        (token.len() >= 32 && valid_name(&project) && (1..=2_000_000_000).contains(&budget))
            .then_some(Self {
                token,
                project,
                budget,
                may_stage_or_promote,
            })
    }

    pub(super) fn run(
        &self,
        sql: &AccountSql,
        key: [u8; 32],
        project: &str,
        bytes: &[u8],
    ) -> std::result::Result<Value, &'static str> {
        let evidence = serde_json::from_slice::<RequestBody>(bytes).map_err(|_| "invalid_plan")?;
        if self.project != project
            || evidence.project != project
            || !valid_name(&evidence.approval_id)
            || evidence.expected_revision == 0
        {
            return Err("invalid_plan");
        }
        let row = load_account_row(sql, false)
            .map_err(|_| "source_unavailable")?
            .ok_or("source_unavailable")?;
        if row.account_hex != evidence.account_hex
            || row.revision as u64 != evidence.expected_revision
            || granular::activation_marker(&row).map_err(|_| "integrity_rejected")?
                != evidence.source
        {
            return Err("source_drift");
        }
        let legacy = match (
            evidence.source.as_str(),
            evidence.target.as_str(),
            evidence.expected_generation,
        ) {
            ("MWDO", "MWGP", 0) => true,
            ("MWGP", "MWG5", 1) => false,
            _ => return Err("unsupported_transition"),
        };
        let action = evidence.action.as_str();
        if !matches!(
            action,
            "stage" | "validate" | "promote" | "abort" | "preflight"
        ) || (!legacy && action == "validate")
        {
            return Err("unsupported_action");
        }
        if !self.may_stage_or_promote && action != "preflight" {
            return Err("preflight_only");
        }
        if action != "abort" {
            // Bounded validation reads the staged history commitment, and
            // staging/promotion have independent capacity checks. Avoid opening
            // the entire legacy protocol on each validation call.
            if action != "validate" {
                let row = load(sql)
                    .map_err(|_| "source_unavailable")?
                    .ok_or("source_unavailable")?;
                let preflight =
                    granular::activation_preflight(sql, key, project, &row, self.budget, action == "preflight")
                        .map_err(|error| migration_error(&error))?;
                if action == "preflight" {
                    if !legacy {
                        granular::validate_outcomes_source(sql, &key, project, &row)
                            .map_err(|error| migration_error(&error))?;
                    }
                    return Ok(preflight);
                }
                if preflight["withinBudget"] != true {
                    return Err("migration_reserve_deficit");
                }
            }
        }
        let result = if legacy {
            if action == "abort" {
                granular::abort_legacy_staging(sql, &row)
            } else {
                let step = if action == "validate" {
                    "validate_history"
                } else {
                    action
                };
                granular::migrate(sql, key, project, step, Some(self.budget))
            }
        } else {
            granular::convert_history(
                sql,
                key,
                project,
                action,
                None,
                Some(&json!({
                    "admissionBudgetBytes": self.budget,
                    "segmentedAttempts": true,
                    "indexedAttempts": true,
                    "indexedOutcomes": true,
                })),
                Some(self.budget),
            )
        };
        let code = match &result {
            Ok(_) => "applied",
            Err(error) => migration_error(error),
        };
        console_log!(
            "{}",
            json!({
                "event": "marmot_persistence_activation", "approvalId": evidence.approval_id,
                "projectId": project, "source": evidence.source, "target": evidence.target,
                "revision": evidence.expected_revision, "action": action, "outcome": code
            })
        );
        result.map_err(|_| code)
    }
}

fn migration_error(error: &str) -> &'static str {
    if error.contains("revision_conflict") {
        "source_drift"
    } else if error.contains("incomplete") {
        "incomplete_stage"
    } else if error == "migration_reserve_deficit" {
        "migration_reserve_deficit"
    } else if error.starts_with("prepared publication exceeds") {
        "prepared_publication_too_large"
    } else if error.starts_with("receipt exceeds") {
        "publication_receipt_too_large"
    } else if error.starts_with("attempt history exceeds") {
        "publication_attempt_history_not_encodable"
    } else if error.starts_with("push outcome exceeds") {
        "publication_push_outcome_not_encodable"
    } else if error.starts_with("retired operation exceeds") {
        "retired_operation_not_encodable"
    } else if error.starts_with("reserved KeyPackage identity") {
        "reserved_key_package_identity_conflict"
    } else if error == granular::KEY_PACKAGE_SLOT_CAPACITY {
        "key_package_slot_unavailable"
    } else if error == "granular protocol capacity exhausted" {
        "protocol_snapshot_too_large"
    } else if error.contains("envelope") || error.contains("capacity") {
        "unsupported_envelope"
    } else {
        "integrity_or_storage_rejected"
    }
}
