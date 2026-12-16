//! Export and restore of a version 2 operational backup.
//!
//! Opening the store applies the binary's migration SQL. Restore then
//! replaces the retained tables inside one transaction. A failed insert rolls
//! the previous rows back. Catalog publication, leases, sealed credentials,
//! and notification claims are cleared so the restored file does not resume
//! monitoring or replay alerts.

use rusqlite::{params_from_iter, types::ValueRef, Connection, OptionalExtension, ToSql};
use serde_json::Value;
use watchdog_core::operational_backup::{
    open_operational_backup, seal_operational_backup, OpenedOperationalBackup,
    OperationalBackupInput, OperationalTable,
};

use super::SqliteStore;
use crate::model::StoreError;
use crate::schema::MIGRATIONS;

const TABLES: &[&str] = &[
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

/// How many operational tables and rows a restore wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperationalRestoreReport {
    pub tables: usize,
    pub rows: usize,
    pub monitoring_paused: bool,
}

impl SqliteStore {
    /// Reads retained operational rows. Secret columns never leave the database.
    pub fn export_operational_backup(
        &self,
        customer_id: &str,
        created_at: i64,
    ) -> Result<String, StoreError> {
        let conn = self.lock()?;
        let schema = schema_ids(&conn)?;
        let tables = read_tables(&conn)?;
        seal_operational_backup(OperationalBackupInput {
            customer_id: customer_id.to_string(),
            created_at,
            schema,
            tables,
        })
        .map_err(StoreError::Database)
    }

    /// Replaces retained rows in this already-migrated database.
    ///
    /// `customer_id` has to match the document. The backup schema has to be a
    /// prefix of this binary's migrations. Monitoring is left unpublished.
    pub fn restore_operational_backup(
        &self,
        customer_id: &str,
        document: &str,
    ) -> Result<OperationalRestoreReport, StoreError> {
        let conn = self.lock()?;
        let binary: Vec<&str> = MIGRATIONS.iter().map(|(id, _)| *id).collect();
        let opened = open_operational_backup(document, customer_id, &binary)
            .map_err(StoreError::Database)?;
        let applied = schema_ids(&conn)?;
        if applied.len() != binary.len()
            || applied
                .iter()
                .zip(binary.iter())
                .any(|(have, want)| have != want)
        {
            return Err(StoreError::Database("schema_unsupported".into()));
        }
        write_tables(&conn, &opened)?;
        let rows = opened.tables.iter().map(|table| table.rows.len()).sum();
        Ok(OperationalRestoreReport {
            tables: opened.tables.len(),
            rows,
            monitoring_paused: opened.monitoring_paused,
        })
    }
}

fn schema_ids(conn: &Connection) -> Result<Vec<String>, StoreError> {
    let applied = super::applied_ids(conn)?;
    let ordered: Vec<String> = MIGRATIONS
        .iter()
        .filter(|(id, _)| applied.iter().any(|row| row == id))
        .map(|(id, _)| (*id).to_string())
        .collect();
    if ordered.is_empty() {
        return Err(StoreError::Database("schema_unsupported".into()));
    }
    Ok(ordered)
}

fn read_tables(conn: &Connection) -> Result<Vec<OperationalTable>, StoreError> {
    let mut tables = Vec::new();
    for name in TABLES {
        if !table_exists(conn, name)? {
            continue;
        }
        let columns = export_columns(conn, name)?;
        if columns.is_empty() {
            return Err(StoreError::Database("backup refuses key material".into()));
        }
        let quoted: Vec<String> = columns
            .iter()
            .map(|column| format!("\"{column}\""))
            .collect();
        let order = (1..=columns.len())
            .map(|index| index.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {} FROM \"{name}\" ORDER BY {order}",
            quoted.join(", ")
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut rows_iter = stmt.query([])?;
        let mut rows = Vec::new();
        while let Some(sqlite_row) = rows_iter.next()? {
            let mut row = Vec::with_capacity(columns.len());
            for index in 0..columns.len() {
                row.push(read_cell(sqlite_row.get_ref(index)?)?);
            }
            rows.push(row);
        }
        tables.push(OperationalTable {
            name: (*name).to_string(),
            columns,
            rows,
        });
    }
    Ok(tables)
}

fn write_tables(conn: &Connection, opened: &OpenedOperationalBackup) -> Result<(), StoreError> {
    for table in &opened.tables {
        if !TABLES.contains(&table.name.as_str()) || !table_exists(conn, &table.name)? {
            return Err(StoreError::Database("schema_unsupported".into()));
        }
        let have = export_columns(conn, &table.name)?;
        for column in &table.columns {
            if !have.iter().any(|existing| existing == column) {
                return Err(StoreError::Database("schema_unsupported".into()));
            }
        }
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "UPDATE catalog_head SET revision_id = NULL;
         DELETE FROM scheduler_leases;
         DELETE FROM heartbeat_nonces;
         DELETE FROM catalog_credentials;",
    )?;
    for table in &opened.tables {
        tx.execute(&format!("DELETE FROM \"{}\"", table.name), [])?;
        if table.rows.is_empty() {
            continue;
        }
        let cols = table
            .columns
            .iter()
            .map(|column| format!("\"{column}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let placeholders = (1..=table.columns.len())
            .map(|index| format!("?{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "INSERT INTO \"{}\" ({cols}) VALUES ({placeholders})",
            table.name
        );
        for row in &table.rows {
            if row.len() != table.columns.len() {
                return Err(StoreError::Database(
                    "backup row is not a stored value".into(),
                ));
            }
            let values = row.iter().map(bind_cell).collect::<Result<Vec<_>, _>>()?;
            tx.execute(&sql, params_from_iter(values.iter()))?;
        }
    }
    tx.execute_batch(
        "INSERT INTO catalog_head (singleton, revision_id, generation)
         VALUES (1, NULL, 0)
         ON CONFLICT(singleton) DO UPDATE SET revision_id = NULL;",
    )?;
    tx.commit()?;
    Ok(())
}

fn export_columns(conn: &Connection, table: &str) -> Result<Vec<String>, StoreError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{table}\")"))?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names
        .into_iter()
        .filter(|name| ident_ok(name) && !forbidden_column(name))
        .collect())
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool, StoreError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false))
}

fn read_cell(value: ValueRef<'_>) -> Result<Value, StoreError> {
    match value {
        ValueRef::Null => Ok(Value::Null),
        ValueRef::Integer(number) => Ok(Value::from(number)),
        ValueRef::Text(bytes) => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| StoreError::Database("backup row is not a stored value".into()))?;
            Ok(Value::String(text.to_string()))
        }
        ValueRef::Real(_) | ValueRef::Blob(_) => {
            Err(StoreError::Database("backup refuses key material".into()))
        }
    }
}

enum SqlValue {
    Null,
    Integer(i64),
    Text(String),
}

impl ToSql for SqlValue {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        match self {
            Self::Null => Ok(rusqlite::types::ToSqlOutput::from(rusqlite::types::Null)),
            Self::Integer(number) => number.to_sql(),
            Self::Text(text) => text.to_sql(),
        }
    }
}

fn bind_cell(value: &Value) -> Result<SqlValue, StoreError> {
    match value {
        Value::Null => Ok(SqlValue::Null),
        Value::Number(number) => number
            .as_i64()
            .map(SqlValue::Integer)
            .ok_or_else(|| StoreError::Database("backup row is not a stored value".into())),
        Value::String(text) => Ok(SqlValue::Text(text.clone())),
        _ => Err(StoreError::Database(
            "backup row is not a stored value".into(),
        )),
    }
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

fn forbidden_column(name: &str) -> bool {
    let folded: String = name
        .chars()
        .filter(|ch| *ch != '_' && *ch != '-')
        .flat_map(char::to_lowercase)
        .collect();
    folded.contains("token")
        || folded.contains("secret")
        || folded.contains("nsec")
        || folded.contains("ciphertext")
        || folded.contains("nonce")
        || folded.contains("welcome")
        || folded.contains("privatekey")
        || folded.contains("apikey")
        || folded.contains("authorization")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn restored_rows_match_and_notifications_do_not_replay() {
        let source = SqliteStore::memory().unwrap();
        {
            let conn = source.lock().unwrap();
            conn.execute(
                "INSERT INTO incidents (
                    id, monitor_id, project_id, status, kind, severity, opened_at,
                    open_reason, updated_at
                 ) VALUES ('inc-1', 'api', 'orders', 'closed', 'down', 'critical', 10, 'down', 11)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO check_history (monitor_id, checked_at, status, latency_ms, error_class)
                 VALUES ('api', 10, 'healthy', 12, NULL)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO alert_outbox (
                    id, alert_class, incident_id, monitor_id, project_id, dedupe_key,
                    destination, severity, state, payload_text, attempt_count,
                    next_attempt_at, claim_until, created_at, updated_at
                 ) VALUES (
                    'alert-1', 'incident', 'inc-1', 'api', 'orders', 'dedupe-1',
                    'marmot', 'critical', 'queued', 'PAYLOAD-MARKER-9f3c', 1,
                    20, 30, 10, 11
                 )",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO catalog_revisions (id, document, hash, author, created_at)
                 VALUES (4, '{\"version\":1}', 'hash', 'ada', 10)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO catalog_head (singleton, revision_id, generation) VALUES (1, 4, 2)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO catalog_credentials (id, project_id, nonce, ciphertext, usable)
                 VALUES ('cred', 'orders', X'01', X'02', 1)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO scheduler_leases (job_name, owner, lease_until) VALUES ('checks', 'owner', 99)",
                [],
            )
            .unwrap();
        }
        let document = source
            .export_operational_backup("ada", 1_700_000_000_000)
            .unwrap();
        assert!(!document.contains("PAYLOAD-MARKER-9f3c"));
        assert!(!document.contains("ciphertext"));

        let restored = SqliteStore::memory().unwrap();
        restored
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO incidents (
                    id, monitor_id, project_id, status, kind, severity, opened_at,
                    open_reason, updated_at
                 ) VALUES ('keep', 'api', 'orders', 'closed', 'down', 'critical', 1, 'down', 1)",
                [],
            )
            .unwrap();
        let report = restored
            .restore_operational_backup("ada", &document)
            .unwrap();
        assert!(report.monitoring_paused);
        assert!(report.rows >= 3);
        {
            let conn = restored.lock().unwrap();
            assert_eq!(count(&conn, "SELECT COUNT(*) FROM incidents"), 1);
            assert_eq!(
                count(&conn, "SELECT COUNT(*) FROM incidents WHERE id = 'inc-1'"),
                1
            );
            assert_eq!(count(&conn, "SELECT COUNT(*) FROM check_history"), 1);
            assert_eq!(
                count(
                    &conn,
                    "SELECT COUNT(*) FROM alert_outbox WHERE state IN ('queued', 'retrying')"
                ),
                0
            );
            let state: String = conn
                .query_row("SELECT state FROM alert_outbox", [], |row| row.get(0))
                .unwrap();
            assert_eq!(state, "historical");
            let payload: String = conn
                .query_row("SELECT payload_text FROM alert_outbox", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert!(payload.is_empty());
            assert_eq!(
                count(&conn, "SELECT COUNT(*) FROM catalog_revisions WHERE id = 4"),
                1
            );
            let head: Option<i64> = conn
                .query_row("SELECT revision_id FROM catalog_head", [], |row| row.get(0))
                .unwrap();
            assert!(head.is_none());
            assert_eq!(count(&conn, "SELECT COUNT(*) FROM catalog_credentials"), 0);
            assert_eq!(count(&conn, "SELECT COUNT(*) FROM scheduler_leases"), 0);
            assert_eq!(
                count(&conn, "SELECT COUNT(*) FROM schema_migrations"),
                MIGRATIONS.len() as i64
            );
        }

        let again = restored
            .restore_operational_backup("ada", &document)
            .unwrap();
        assert_eq!(again.rows, report.rows);
        assert_eq!(
            count(&restored.lock().unwrap(), "SELECT COUNT(*) FROM incidents"),
            1
        );

        let mut corrupt = document.clone();
        let at = corrupt.find("\"integrity\":\"").unwrap() + "\"integrity\":\"".len();
        let flip = if corrupt.as_bytes()[at] == b'a' {
            'b'
        } else {
            'a'
        };
        corrupt.replace_range(at..at + 1, &flip.to_string());
        assert!(restored
            .restore_operational_backup("ada", &corrupt)
            .is_err());
        assert_eq!(
            count(
                &restored.lock().unwrap(),
                "SELECT COUNT(*) FROM incidents WHERE id = 'inc-1'"
            ),
            1
        );
        assert!(restored
            .restore_operational_backup("bob", &document)
            .is_err());

        let binary: Vec<&str> = MIGRATIONS.iter().map(|(id, _)| *id).collect();
        let opened = open_operational_backup(&document, "ada", &binary).unwrap();
        let mut tables = opened.tables.clone();
        let incidents = tables
            .iter_mut()
            .find(|table| table.name == "incidents")
            .unwrap();
        incidents.rows.push(incidents.rows[0].clone());
        let bad = seal_operational_backup(OperationalBackupInput {
            customer_id: opened.customer_id,
            created_at: opened.created_at,
            schema: opened.schema,
            tables,
        })
        .unwrap();
        assert!(restored.restore_operational_backup("ada", &bad).is_err());
        assert_eq!(
            count(
                &restored.lock().unwrap(),
                "SELECT COUNT(*) FROM incidents WHERE id = 'inc-1'"
            ),
            1
        );
    }
}
