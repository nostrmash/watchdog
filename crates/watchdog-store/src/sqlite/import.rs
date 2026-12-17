//! Import a Wrangler D1 SQL export into a local SQLite file for operational backup.

use std::path::Path;

use rusqlite::Connection;

use super::SqliteStore;
use crate::model::StoreError;

const MAX_WRANGLER_IMPORT_BYTES: usize = 64 * 1024 * 1024;

/// Applies a Wrangler `d1 export` file to a fresh SQLite database, then opens
/// it through the native migration path so `d1_migrations` reconcile applies.
pub fn import_wrangler_sql_dump(database: &Path, sql: &Path) -> Result<(), StoreError> {
    let bytes = std::fs::read(sql).map_err(|error| StoreError::Database(error.to_string()))?;
    if bytes.len() > MAX_WRANGLER_IMPORT_BYTES {
        return Err(StoreError::Database("wrangler export is too large".into()));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| StoreError::Database("wrangler export is not UTF-8".into()))?;
    if database.exists() {
        std::fs::remove_file(database).map_err(|error| StoreError::Database(error.to_string()))?;
    }
    if let Some(parent) = database.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|error| StoreError::Database(error.to_string()))?;
        }
    }
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(database)
            .map_err(|error| StoreError::Database(error.to_string()))?;
        let conn = Connection::open(database)?;
        conn.execute_batch(text)?;
    }
    let _store = SqliteStore::open(database)?;
    Ok(())
}

/// Imports remote SQL, then seals the same version 2 document as a local backup.
pub fn operational_backup_from_wrangler_sql(
    database: &Path,
    sql: &Path,
    customer_id: &str,
    created_at: i64,
) -> Result<String, StoreError> {
    import_wrangler_sql_dump(database, sql)?;
    let store = SqliteStore::open(database)?;
    store.export_operational_backup(customer_id, created_at)
}
