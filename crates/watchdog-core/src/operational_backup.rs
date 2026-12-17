//! Version 2 operational backup.
//!
//! The document carries retained operational rows, a schema prefix, and a
//! SHA-256 integrity tag. It does not carry plaintext keys, probe tokens,
//! sealed credential ciphertext, Marmot conversations, or MLS state. Live
//! notification claims are rewritten so a restore cannot replay them, and
//! monitoring stays paused until the operator publishes the catalog again.

use sha2::{Digest, Sha256};

use crate::hosted::{
    check_upgrade, local_cost, plan_upgrade, LIMITS, PRODUCTION_DATABASE_ID,
    PRODUCTION_NAMESPACE_ID,
};
use crate::redact::contains_credential;

const VERSION: u64 = 2;
const TEXT_LIMIT: usize = 16_384;

const ALLOWED_TABLES: &[&str] = &[
    "monitor_state",
    "incidents",
    "check_history",
    "check_rollups",
    "maintenance_windows",
    "catalog_revisions",
    "catalog_audits",
    "vendor_checks",
    "observed_versions",
    "scheduler_runs",
    "alert_outbox",
];

const DOCUMENT_KEYS: &[&str] = &[
    "version",
    "customerId",
    "createdAt",
    "schema",
    "monitoringPaused",
    "tables",
    "excluded",
    "integrity",
];

const EXCLUDED: &[&str] = &[
    "nsec",
    "probe tokens",
    "sealed credentials",
    "Marmot conversation",
    "MLS state",
    "cryptographic snapshot",
    "scheduler leases",
    "notification payloads",
];

/// One operational table after secret columns have been removed.
#[derive(Clone, Debug, PartialEq)]
pub struct OperationalTable {
    pub name: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
}

/// What the caller read from an isolated database.
pub struct OperationalBackupInput {
    pub customer_id: String,
    pub created_at: i64,
    pub schema: Vec<String>,
    pub tables: Vec<OperationalTable>,
}

/// A backup whose integrity, customer, and schema prefix have been checked.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenedOperationalBackup {
    pub customer_id: String,
    pub created_at: i64,
    pub schema: Vec<String>,
    pub pending_migrations: Vec<String>,
    pub tables: Vec<OperationalTable>,
    pub monitoring_paused: bool,
}

/// Builds the version 2 document. Secret columns are dropped. Queued and
/// retrying notification rows become `historical` and lose their claim.
pub fn seal_operational_backup(input: OperationalBackupInput) -> Result<String, String> {
    validate_customer(&input.customer_id)?;
    if input.created_at < 0 {
        return Err("backup is not accepted".into());
    }
    let schema_refs: Vec<&str> = input.schema.iter().map(String::as_str).collect();
    if schema_refs.is_empty() {
        return Err("schema_unsupported".into());
    }
    check_upgrade(&schema_refs, &schema_refs, false)?;
    let tables = normalize_tables(input.tables)?;
    let body = serde_json::json!({
        "version": VERSION,
        "customerId": input.customer_id,
        "createdAt": input.created_at,
        "schema": input.schema,
        "monitoringPaused": true,
        "tables": tables.iter().map(table_value).collect::<Vec<_>>(),
        "excluded": EXCLUDED,
    });
    refuse_production_markers(&canonical(&body))?;
    let integrity = hex::encode(Sha256::digest(canonical(&body).as_bytes()));
    let mut document = body;
    document
        .as_object_mut()
        .ok_or_else(|| "backup is not JSON".to_string())?
        .insert(
            "integrity".to_string(),
            serde_json::Value::String(integrity),
        );
    Ok(document.to_string())
}

/// Checks the tag, the customer, and that `schema` is a prefix of `binary_schema`.
pub fn open_operational_backup(
    document: &str,
    expected_customer: &str,
    binary_schema: &[&str],
) -> Result<OpenedOperationalBackup, String> {
    validate_customer(expected_customer)?;
    refuse_production_markers(document)?;
    if contains_credential(document) {
        return Err("backup refuses key material".into());
    }
    let value: serde_json::Value =
        serde_json::from_str(document).map_err(|_| "backup is not JSON".to_string())?;
    let object = value
        .as_object()
        .ok_or_else(|| "backup is not JSON".to_string())?;
    for key in object.keys() {
        if !DOCUMENT_KEYS.contains(&key.as_str()) {
            return Err("backup contains a field the restore does not accept".into());
        }
    }
    let integrity = object
        .get("integrity")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "backup integrity does not match".to_string())?;
    let mut body = value.clone();
    body.as_object_mut()
        .ok_or_else(|| "backup is not JSON".to_string())?
        .remove("integrity");
    let actual = hex::encode(Sha256::digest(canonical(&body).as_bytes()));
    if actual.len() != integrity.len() || actual.bytes().zip(integrity.bytes()).any(|(a, b)| a != b)
    {
        return Err("backup integrity does not match".into());
    }
    if object.get("version").and_then(serde_json::Value::as_u64) != Some(VERSION) {
        return Err("backup version is not accepted".into());
    }
    if object
        .get("monitoringPaused")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
    {
        return Err("backup would activate monitoring".into());
    }
    let customer_id = object
        .get("customerId")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "backup is not JSON".to_string())?;
    validate_customer(customer_id)?;
    if customer_id != expected_customer {
        return Err("backup belongs to a different customer".into());
    }
    let created_at = object
        .get("createdAt")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| "backup is not accepted".to_string())?;
    if created_at < 0 {
        return Err("backup is not accepted".into());
    }
    let schema = string_list(
        object
            .get("schema")
            .ok_or_else(|| "schema_unsupported".to_string())?,
    )?;
    if schema.is_empty() {
        return Err("schema_unsupported".into());
    }
    let schema_refs: Vec<&str> = schema.iter().map(String::as_str).collect();
    let pending_migrations = plan_upgrade(&schema_refs, binary_schema)?;
    let tables_value = object
        .get("tables")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "backup is not JSON".to_string())?;
    let mut tables = Vec::with_capacity(tables_value.len());
    let mut seen = Vec::new();
    for table in tables_value {
        let table = parse_table(table)?;
        if seen.iter().any(|name: &String| name == &table.name) {
            return Err("backup contains a field the restore does not accept".into());
        }
        seen.push(table.name.clone());
        tables.push(table);
    }
    let tables = normalize_tables(tables)?;
    let excluded = object
        .get("excluded")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "backup contains a field the restore does not accept".to_string())?;
    if excluded.len() != EXCLUDED.len() {
        return Err("backup contains a field the restore does not accept".into());
    }
    for (label, expected) in excluded.iter().zip(EXCLUDED) {
        if label.as_str() != Some(*expected) {
            return Err("backup contains a field the restore does not accept".into());
        }
    }
    Ok(OpenedOperationalBackup {
        customer_id: customer_id.to_string(),
        created_at,
        schema,
        pending_migrations,
        tables,
        monitoring_paused: true,
    })
}

/// True when the document is JSON and its `version` is 2.
pub fn is_operational_backup(document: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(document)
        .ok()
        .and_then(|value| value.get("version").and_then(serde_json::Value::as_u64))
        == Some(VERSION)
}

/// A backup used as proof of retention has to be this recent.
pub const OFFBOARD_BACKUP_MAX_AGE_MS: i64 = 24 * 60 * 60 * 1000;

/// `export` matches the document just read from the live database.
///
/// A valid file is not enough. The schema and retained rows have to be the
/// ones in `live`, and `createdAt` has to fall inside `max_age_ms` of `now_ms`.
pub fn backup_matches_live(
    export: &str,
    live: &str,
    customer_id: &str,
    binary_schema: &[&str],
    now_ms: i64,
    max_age_ms: i64,
) -> Result<(), String> {
    if max_age_ms <= 0 || now_ms < 0 {
        return Err("backup is not a current retention of this database".into());
    }
    let saved = open_operational_backup(export, customer_id, binary_schema)?;
    let current = open_operational_backup(live, customer_id, binary_schema)?;
    if !saved.monitoring_paused || !current.monitoring_paused {
        return Err("backup would activate monitoring".into());
    }
    if saved.created_at > now_ms.saturating_add(120_000)
        || now_ms.saturating_sub(saved.created_at) > max_age_ms
    {
        return Err("backup is not a current retention of this database".into());
    }
    if saved.schema != current.schema
        || tables_fingerprint(&saved.tables) != tables_fingerprint(&current.tables)
    {
        return Err("backup does not match the live database".into());
    }
    Ok(())
}

/// Upper bound for one `wrangler d1 execute --file` payload.
pub const OPERATIONAL_RESTORE_SQL_BATCH_BYTES: usize = 512 * 1024;

/// SQL batches that clear paused operational state and reload a version 2 backup
/// into remote D1. Credentials, leases, and catalog publication stay cleared.
pub fn operational_restore_sql_batches(
    opened: &OpenedOperationalBackup,
) -> Result<Vec<String>, String> {
    if !opened.monitoring_paused {
        return Err("restore would activate monitoring".into());
    }
    for table in &opened.tables {
        if !ALLOWED_TABLES.contains(&table.name.as_str()) || !ident_ok(&table.name) {
            return Err("backup contains a field the restore does not accept".into());
        }
        for column in &table.columns {
            if !ident_ok(column) {
                return Err("backup contains a field the restore does not accept".into());
            }
        }
    }
    let mut batches = Vec::new();
    let mut current = String::new();
    push_restore_line(&mut current, &mut batches, "PRAGMA foreign_keys=OFF;")?;
    push_restore_line(
        &mut current,
        &mut batches,
        "UPDATE catalog_head SET revision_id = NULL;",
    )?;
    push_restore_line(&mut current, &mut batches, "DELETE FROM scheduler_leases;")?;
    push_restore_line(&mut current, &mut batches, "DELETE FROM heartbeat_nonces;")?;
    push_restore_line(
        &mut current,
        &mut batches,
        "DELETE FROM catalog_credentials;",
    )?;
    for name in ALLOWED_TABLES {
        if opened.tables.iter().any(|table| table.name == *name) {
            push_restore_line(
                &mut current,
                &mut batches,
                &format!("DELETE FROM \"{name}\";"),
            )?;
        }
    }
    let mut tables = opened.tables.clone();
    tables.sort_by(|left, right| left.name.cmp(&right.name));
    for table in &tables {
        for row in &table.rows {
            push_restore_line(&mut current, &mut batches, &insert_sql(table, row)?)?;
        }
    }
    push_restore_line(
        &mut current,
        &mut batches,
        "INSERT INTO catalog_head (singleton, revision_id, generation) VALUES (1, NULL, 0) ON CONFLICT(singleton) DO UPDATE SET revision_id = NULL;",
    )?;
    push_restore_line(&mut current, &mut batches, "PRAGMA foreign_keys=ON;")?;
    if !current.is_empty() {
        batches.push(current);
    }
    Ok(batches)
}

fn push_restore_line(
    current: &mut String,
    batches: &mut Vec<String>,
    line: &str,
) -> Result<(), String> {
    let extra = if current.is_empty() {
        line.len()
    } else {
        line.len() + 1
    };
    if !current.is_empty() && current.len() + extra > OPERATIONAL_RESTORE_SQL_BATCH_BYTES {
        batches.push(std::mem::take(current));
    }
    if !current.is_empty() {
        current.push('\n');
    }
    current.push_str(line);
    Ok(())
}

fn insert_sql(table: &OperationalTable, row: &[serde_json::Value]) -> Result<String, String> {
    if row.len() != table.columns.len() {
        return Err("backup row is not a stored value".into());
    }
    let cols = table
        .columns
        .iter()
        .map(|column| format!("\"{column}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let values = row
        .iter()
        .map(sql_literal)
        .collect::<Result<Vec<_>, _>>()?
        .join(", ");
    Ok(format!(
        "INSERT INTO \"{}\" ({cols}) VALUES ({values});",
        table.name
    ))
}

fn sql_literal(value: &serde_json::Value) -> Result<String, String> {
    match value {
        serde_json::Value::Null => Ok("NULL".into()),
        serde_json::Value::Number(number) => number
            .as_i64()
            .map(|item| item.to_string())
            .ok_or_else(|| "backup row is not a stored value".into()),
        serde_json::Value::String(text) => {
            scan_text(text)?;
            Ok(format!("'{}'", text.replace('\'', "''")))
        }
        _ => Err("backup row is not a stored value".into()),
    }
}

fn tables_fingerprint(tables: &[OperationalTable]) -> String {
    let value = serde_json::Value::Array(tables.iter().map(table_value).collect());
    hex::encode(Sha256::digest(canonical(&value).as_bytes()))
}

fn validate_customer(customer_id: &str) -> Result<(), String> {
    crate::hosted::plan_provision(customer_id, "Restore")
        .map(|_| ())
        .map_err(|_| "customer id is not usable for a dedicated instance".to_string())
}

fn normalize_tables(tables: Vec<OperationalTable>) -> Result<Vec<OperationalTable>, String> {
    let mut seen = Vec::new();
    let mut normalized = Vec::with_capacity(tables.len());
    let cap = history_cap()?;
    for table in tables {
        if !ALLOWED_TABLES.contains(&table.name.as_str()) || !ident_ok(&table.name) {
            return Err("backup contains a field the restore does not accept".into());
        }
        if seen.iter().any(|name: &String| name == &table.name) {
            return Err("backup contains a field the restore does not accept".into());
        }
        seen.push(table.name.clone());
        if table.rows.len() as u64 > cap {
            return Err("check history is outside the hosted retention cap".into());
        }
        let mut keep = Vec::new();
        let mut redact = Vec::new();
        for column in &table.columns {
            if !ident_ok(column) || table.columns.iter().filter(|item| *item == column).count() > 1
            {
                return Err("backup contains a field the restore does not accept".into());
            }
            match column_policy(column) {
                ColumnPolicy::Drop => continue,
                ColumnPolicy::Redact => {
                    redact.push(column.clone());
                    keep.push(column.clone());
                }
                ColumnPolicy::Keep => keep.push(column.clone()),
            }
        }
        if keep.is_empty() {
            return Err("backup refuses key material".into());
        }
        let keep_at: Vec<usize> = table
            .columns
            .iter()
            .enumerate()
            .filter(|(_, column)| keep.iter().any(|kept| kept == *column))
            .map(|(index, _)| index)
            .collect();
        let mut rows = Vec::with_capacity(table.rows.len());
        for row in &table.rows {
            if row.len() != table.columns.len() {
                return Err("backup row is not a stored value".into());
            }
            let mut kept = Vec::with_capacity(keep_at.len());
            for index in &keep_at {
                let mut value = cell(&row[*index])?;
                if redact.iter().any(|column| column == &keep[kept.len()]) {
                    value = serde_json::Value::String(String::new());
                }
                kept.push(value);
            }
            rewrite_notification(&table.name, &keep, &mut kept);
            for value in &kept {
                if let serde_json::Value::String(text) = value {
                    scan_text(text)?;
                    if text.starts_with('{') || text.starts_with('[') {
                        if let Ok(nested) = serde_json::from_str::<serde_json::Value>(text) {
                            reject_nested(&nested)?;
                        }
                    }
                }
            }
            rows.push(kept);
        }
        normalized.push(OperationalTable {
            name: table.name,
            columns: keep,
            rows,
        });
    }
    normalized.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(normalized)
}

fn rewrite_notification(table: &str, columns: &[String], row: &mut [serde_json::Value]) {
    if table != "alert_outbox" {
        return;
    }
    if let Some(index) = columns.iter().position(|column| column == "state") {
        let state = row[index].as_str().unwrap_or("");
        if state != "relay_accepted" && state != "failed" {
            row[index] = serde_json::Value::String("historical".into());
        }
    }
    if let Some(index) = columns.iter().position(|column| column == "claim_until") {
        row[index] = serde_json::Value::Null;
    }
}

fn cell(value: &serde_json::Value) -> Result<serde_json::Value, String> {
    match value {
        serde_json::Value::Null => Ok(serde_json::Value::Null),
        serde_json::Value::String(text) => {
            if text.len() > TEXT_LIMIT {
                return Err("backup row is outside the hosted cap".into());
            }
            Ok(serde_json::Value::String(text.clone()))
        }
        serde_json::Value::Number(number) => {
            if number.as_i64().is_none() {
                return Err("backup row is not a stored value".into());
            }
            Ok(serde_json::Value::Number(number.clone()))
        }
        _ => Err("backup row is not a stored value".into()),
    }
}

fn scan_text(text: &str) -> Result<(), String> {
    if contains_credential(text)
        || text.contains(PRODUCTION_DATABASE_ID)
        || text.contains(PRODUCTION_NAMESPACE_ID)
    {
        return Err("backup refuses key material".into());
    }
    Ok(())
}

fn reject_nested(value: &serde_json::Value) -> Result<(), String> {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                if forbidden_column(key) {
                    return Err("backup refuses key material".into());
                }
                reject_nested(child)?;
            }
            Ok(())
        }
        serde_json::Value::Array(items) => {
            for item in items {
                reject_nested(item)?;
            }
            Ok(())
        }
        serde_json::Value::String(text) => scan_text(text),
        serde_json::Value::Null | serde_json::Value::Number(_) | serde_json::Value::Bool(_) => {
            Ok(())
        }
    }
}

fn parse_table(value: &serde_json::Value) -> Result<OperationalTable, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "backup is not JSON".to_string())?;
    for key in object.keys() {
        if key != "name" && key != "columns" && key != "rows" {
            return Err("backup contains a field the restore does not accept".into());
        }
    }
    let name = object
        .get("name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "backup is not JSON".to_string())?
        .to_string();
    let columns = string_list(
        object
            .get("columns")
            .ok_or_else(|| "backup is not JSON".to_string())?,
    )?;
    let rows_value = object
        .get("rows")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "backup is not JSON".to_string())?;
    let mut rows = Vec::with_capacity(rows_value.len());
    for row in rows_value {
        let row = row
            .as_array()
            .ok_or_else(|| "backup row is not a stored value".to_string())?;
        rows.push(row.clone());
    }
    Ok(OperationalTable {
        name,
        columns,
        rows,
    })
}

fn string_list(value: &serde_json::Value) -> Result<Vec<String>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| "backup is not JSON".to_string())?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .as_str()
            .ok_or_else(|| "schema_unsupported".to_string())?;
        out.push(text.to_string());
    }
    Ok(out)
}

fn table_value(table: &OperationalTable) -> serde_json::Value {
    serde_json::json!({
        "name": table.name,
        "columns": table.columns,
        "rows": table.rows,
    })
}

fn history_cap() -> Result<u64, String> {
    Ok(local_cost(
        LIMITS.max_monitors as u64,
        LIMITS.min_interval_seconds as u64,
        1,
    )?
    .check_rows_at_retention)
}

fn ident_ok(name: &str) -> bool {
    let mut chars = name.bytes();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {}
        _ => return false,
    }
    (1..=64).contains(&name.len())
        && chars.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

enum ColumnPolicy {
    Keep,
    /// Message body. The column stays so a NOT NULL field can be restored empty.
    Redact,
    Drop,
}

fn column_policy(name: &str) -> ColumnPolicy {
    let folded: String = name
        .chars()
        .filter(|ch| *ch != '_' && *ch != '-')
        .flat_map(char::to_lowercase)
        .collect();
    if folded.contains("payload") || folded.contains("envelope") {
        return ColumnPolicy::Redact;
    }
    if folded.contains("token")
        || folded.contains("secret")
        || folded.contains("nsec")
        || folded.contains("ciphertext")
        || folded.contains("nonce")
        || folded.contains("welcome")
        || folded.contains("privatekey")
        || folded.contains("apikey")
        || folded.contains("authorization")
        || folded == "mls"
        || folded == "snapshot"
        || folded == "conversation"
    {
        ColumnPolicy::Drop
    } else {
        ColumnPolicy::Keep
    }
}

fn forbidden_column(name: &str) -> bool {
    !matches!(column_policy(name), ColumnPolicy::Keep)
}

fn refuse_production_markers(text: &str) -> Result<(), String> {
    if text.contains(PRODUCTION_DATABASE_ID) || text.contains(PRODUCTION_NAMESPACE_ID) {
        Err("backup refuses the production installation".into())
    } else {
        Ok(())
    }
}

fn canonical(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "null".to_string(),
        serde_json::Value::Bool(true) => "true".to_string(),
        serde_json::Value::Bool(false) => "false".to_string(),
        serde_json::Value::Number(number) => number.to_string(),
        serde_json::Value::String(text) => serde_json::Value::String(text.clone()).to_string(),
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", parts.join(","))
        }
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        serde_json::Value::String(key.clone()),
                        canonical(&map[key])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> OperationalBackupInput {
        OperationalBackupInput {
            customer_id: "ada".to_string(),
            created_at: 1_700_000_000_000,
            schema: vec!["0001_init".to_string(), "0002_hardening".to_string()],
            tables: vec![
                OperationalTable {
                    name: "incidents".to_string(),
                    columns: vec![
                        "id".to_string(),
                        "monitor_id".to_string(),
                        "status".to_string(),
                    ],
                    rows: vec![vec![
                        serde_json::json!("inc-1"),
                        serde_json::json!("api"),
                        serde_json::json!("closed"),
                    ]],
                },
                OperationalTable {
                    name: "alert_outbox".to_string(),
                    columns: vec![
                        "id".to_string(),
                        "state".to_string(),
                        "payload_text".to_string(),
                        "claim_until".to_string(),
                        "claim_token".to_string(),
                    ],
                    rows: vec![vec![
                        serde_json::json!("alert-1"),
                        serde_json::json!("queued"),
                        serde_json::json!("PAYLOAD-MARKER-9f3c nsec1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq"),
                        serde_json::json!(50),
                        serde_json::json!("claim-secret"),
                    ]],
                },
                OperationalTable {
                    name: "check_history".to_string(),
                    columns: vec![
                        "monitor_id".to_string(),
                        "checked_at".to_string(),
                        "status".to_string(),
                    ],
                    rows: vec![vec![
                        serde_json::json!("api"),
                        serde_json::json!(10),
                        serde_json::json!("healthy"),
                    ]],
                },
            ],
        }
    }

    #[test]
    fn a_backup_keeps_rows_drops_payloads_and_stops_replay() {
        let document = seal_operational_backup(sample()).unwrap();
        assert!(is_operational_backup(&document));
        assert!(!document.contains("PAYLOAD-MARKER-9f3c"));
        assert!(!document.contains("nsec1"));
        assert!(!document.contains("claim-secret"));
        let opened = open_operational_backup(
            &document,
            "ada",
            &["0001_init", "0002_hardening", "0003_vendor_checks"],
        )
        .unwrap();
        assert_eq!(opened.pending_migrations, vec!["0003_vendor_checks"]);
        assert!(opened.monitoring_paused);
        let history = opened
            .tables
            .iter()
            .find(|table| table.name == "check_history")
            .unwrap();
        assert_eq!(history.rows.len(), 1);
        assert_eq!(history.rows[0][2], serde_json::json!("healthy"));
        let alerts = opened
            .tables
            .iter()
            .find(|table| table.name == "alert_outbox")
            .unwrap();
        let payload = alerts
            .columns
            .iter()
            .position(|column| column == "payload_text")
            .unwrap();
        assert_eq!(alerts.rows[0][payload], serde_json::json!(""));
        assert!(!alerts.columns.iter().any(|column| column.contains("token")));
        let state = alerts
            .columns
            .iter()
            .position(|column| column == "state")
            .unwrap();
        assert_eq!(alerts.rows[0][state], serde_json::json!("historical"));
        let claim = alerts
            .columns
            .iter()
            .position(|column| column == "claim_until")
            .unwrap();
        assert!(alerts.rows[0][claim].is_null());
    }

    #[test]
    fn integrity_customer_schema_and_secrets_are_refused() {
        let document = seal_operational_backup(sample()).unwrap();
        let mut corrupted = document.clone();
        let at = corrupted.find("\"integrity\":\"").unwrap() + "\"integrity\":\"".len();
        let flip = if corrupted.as_bytes()[at] == b'a' {
            'b'
        } else {
            'a'
        };
        corrupted.replace_range(at..at + 1, &flip.to_string());
        assert!(
            open_operational_backup(&corrupted, "ada", &["0001_init", "0002_hardening"])
                .unwrap_err()
                .contains("integrity")
        );
        assert!(
            open_operational_backup(&document, "bob", &["0001_init", "0002_hardening"])
                .unwrap_err()
                .contains("different customer")
        );
        assert!(
            open_operational_backup(&document, "ada", &["0002_hardening"])
                .unwrap_err()
                .contains("schema_unsupported")
        );
        let mut duplicate = sample();
        duplicate.schema = vec!["0001_init".to_string(), "0001_init".to_string()];
        assert!(seal_operational_backup(duplicate).is_err());
        let mut secret = sample();
        secret.tables[0].rows[0][0] = serde_json::json!(PRODUCTION_DATABASE_ID);
        assert!(seal_operational_backup(secret).is_err());
        let mut credential = sample();
        credential.tables.push(OperationalTable {
            name: "catalog_credentials".to_string(),
            columns: vec!["id".to_string()],
            rows: vec![],
        });
        assert!(seal_operational_backup(credential).is_err());
        assert!(!is_operational_backup(
            r#"{"version":1,"catalog":"{}","checkHistoryCount":0,"schema":["0001_init"]}"#
        ));
    }

    #[test]
    fn operational_restore_sql_clears_catalog_head_and_reloads_rows() {
        let schema = ["0001_init", "0002_hardening"];
        let document = seal_operational_backup(sample()).unwrap();
        let opened = open_operational_backup(&document, "ada", &schema).unwrap();
        let batches = operational_restore_sql_batches(&opened).unwrap();
        assert!(!batches.is_empty());
        let joined = batches.join("\n");
        assert!(joined.contains("DELETE FROM scheduler_leases"));
        assert!(joined.contains("INSERT INTO \"incidents\""));
        assert!(joined.contains("revision_id = NULL"));
    }

    #[test]
    fn an_arbitrary_valid_backup_is_not_retention_of_the_live_database() {
        let schema = ["0001_init", "0002_hardening"];
        let saved = seal_operational_backup(sample()).unwrap();
        let now = 1_700_000_000_000;
        assert!(backup_matches_live(&saved, &saved, "ada", &schema, now, 60_000).is_ok());
        assert!(
            backup_matches_live(&saved, &saved, "ada", &schema, now + 86_400_000, 60_000)
                .unwrap_err()
                .contains("not a current retention")
        );
        let mut other = sample();
        other.tables[0].rows[0][1] = serde_json::json!("other-monitor");
        let live = seal_operational_backup(other).unwrap();
        assert!(
            backup_matches_live(&saved, &live, "ada", &schema, now, 60_000)
                .unwrap_err()
                .contains("does not match the live database")
        );
    }
}
