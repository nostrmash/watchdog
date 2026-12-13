//! Job leases and run records.

use rusqlite::params;

use crate::model::StoreError;
use crate::sql;

use super::SqliteStore;

impl SqliteStore {
    pub fn acquire_lease(
        &self,
        name: &str,
        owner: &str,
        until: i64,
        now: i64,
    ) -> Result<bool, StoreError> {
        let conn = self.lock()?;
        let changed = conn.execute(sql::lease::ACQUIRE, params![name, owner, until, now])?;
        Ok(changed > 0)
    }

    pub fn release_lease(&self, name: &str, owner: &str, now: i64) -> Result<(), StoreError> {
        self.lock()?
            .execute(sql::lease::RELEASE, params![now, name, owner])?;
        Ok(())
    }

    pub fn renew_lease(
        &self,
        name: &str,
        owner: &str,
        until: i64,
        now: i64,
    ) -> Result<bool, StoreError> {
        let changed = self
            .lock()?
            .execute(sql::lease::RENEW, params![until, name, owner, now])?;
        Ok(changed > 0)
    }

    pub fn mark_run(
        &self,
        name: &str,
        owner: &str,
        started_at: Option<i64>,
        finished_at: Option<i64>,
        error: Option<&str>,
        success_at: Option<i64>,
    ) -> Result<bool, StoreError> {
        let changed = self.lock()?.execute(
            sql::lease::MARK_RUN,
            params![name, started_at, finished_at, error, success_at, owner],
        )?;
        Ok(changed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::SqliteStore;

    const OLD: &str =
        "11111111-1111-4111-8111-111111111111:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const NEW: &str =
        "22222222-2222-4222-8222-222222222222:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn row(
        store: &SqliteStore,
    ) -> (
        String,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<String>,
    ) {
        store
            .lock()
            .unwrap()
            .query_row(
                "SELECT run_owner, last_started_at, last_finished_at, last_success_at, last_error
                 FROM scheduler_runs WHERE job_name = 'checks'",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .unwrap()
    }

    #[test]
    fn a_start_or_a_failure_keeps_the_revision_that_actually_succeeded() {
        let store = SqliteStore::memory().unwrap();
        assert!(store
            .mark_run("checks", OLD, Some(100), Some(150), None, Some(150))
            .unwrap());

        assert!(store
            .mark_run("checks", NEW, Some(400), None, None, None)
            .unwrap());
        let (owner, started, finished, success, error) = row(&store);
        assert_eq!(owner, OLD);
        assert_eq!(started, Some(400));
        assert_eq!(finished, None);
        assert_eq!(success, Some(150));
        assert_eq!(error, None);

        assert!(store
            .mark_run(
                "checks",
                NEW,
                Some(400),
                Some(480),
                Some("check_cycle_failed"),
                None
            )
            .unwrap());
        let (owner, _, finished, success, error) = row(&store);
        assert_eq!(owner, OLD);
        assert_eq!(finished, Some(480));
        assert_eq!(success, Some(150));
        assert_eq!(error.as_deref(), Some("check_cycle_failed"));

        assert!(store
            .mark_run("checks", NEW, Some(500), None, None, None)
            .unwrap());
        assert!(store
            .mark_run("checks", NEW, Some(500), Some(560), None, Some(560))
            .unwrap());
        let (owner, started, finished, success, error) = row(&store);
        assert_eq!(owner, NEW);
        assert_eq!(started, Some(500));
        assert_eq!(finished, Some(560));
        assert_eq!(success, Some(560));
        assert_eq!(error, None);

        assert!(!store
            .mark_run("checks", OLD, Some(100), Some(180), None, Some(180))
            .unwrap());
        assert_eq!(row(&store).0, NEW);
        assert_eq!(row(&store).3, Some(560));
    }
}
