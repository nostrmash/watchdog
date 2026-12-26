//! The dashboard reads scheduler freshness, why an incident opened, and the
//! delivery words already stored on the outbox.

use rusqlite::Connection;
use serde_json::json;
use watchdog_core::clock::ManualClock;
use watchdog_core::settings::load_settings;
use watchdog_engine::{handle, ApiRequest, ApiResponse, DeliveryOutcome, Engine, Notifier};
use watchdog_store::{OutboxRow, SqliteStore};

const NOW: i64 = 1_700_000_000_000;
const OPERATOR: &str = "operator-token-for-dashboard-evidence";

struct Quiet;

impl Notifier for Quiet {
    async fn deliver_nostr(&self, _: &OutboxRow, _: &str) -> DeliveryOutcome {
        unreachable!()
    }
    async fn deliver_marmot(&self, _: &OutboxRow, _: &str) -> DeliveryOutcome {
        unreachable!()
    }
    async fn deliver_telegram(&self, _: &OutboxRow) -> DeliveryOutcome {
        unreachable!()
    }
    async fn post_webhook(&self, _: watchdog_engine::WebhookRequest) -> Result<u16, String> {
        unreachable!()
    }
}

fn get(key: &str) -> String {
    match key {
        "OPERATOR_TOKEN" => OPERATOR.into(),
        "STATUS_READ_TOKEN" => "reader-token-for-dashboard-evidence".into(),
        "ENABLE_SFS_ALBY" | "ENABLE_SFS_BTCPAY" => "true".into(),
        _ => String::new(),
    }
}

#[tokio::test]
async fn the_dashboard_compares_installed_versions_with_fresh_releases() {
    let dir = std::env::temp_dir().join(format!("watchdog-versions-{}", uuid::Uuid::new_v4()));
    let file = dir.join("test.sqlite");
    let store = SqliteStore::open(&file).unwrap();
    let sql = Connection::open(&file).unwrap();
    sql.execute_batch(
        "INSERT INTO monitor_state (monitor_id, project_id, status, observed_version, updated_at)
         VALUES ('sfs-btcpay', 'smartflowsocial', 'healthy', '2.4.2', 0),
                ('sfs-alby-hub', 'smartflowsocial', 'healthy', '1.2.0', 0);
         INSERT INTO observed_versions (
             monitor_id, installed_version, latest_version, latest_url, security_status, updated_at
         ) VALUES
             ('sfs-btcpay', '2.4.1', 'v2.5.0',
              'https://github.com/btcpayserver/btcpayserver/releases/tag/v2.5.0', 'unknown', 0),
             ('sfs-alby-hub', '1.2.0', 'v1.3.0', NULL, 'unknown', 0);",
    )
    .unwrap();
    sql.execute(
        "INSERT INTO vendor_checks (
            monitor_id, vendor, releases_checked_at, releases_stale, releases_state, coverage, updated_at
         ) VALUES
            ('sfs-btcpay', 'btcpayserver/btcpayserver', ?1, 0, 'fresh', 'partial', ?1),
            ('sfs-alby-hub', 'getAlby/hub', ?1, 1, 'cached', 'partial', ?1)",
        [NOW - 60_000],
    )
    .unwrap();
    let request = |now| {
        let store = &store;
        async move {
            handle(
                &Engine {
                    store,
                    settings: &load_settings(get),
                    get: &get,
                    notifier: &Quiet,
                    clock: &ManualClock::new(now),
                },
                ApiRequest::MonitorsOverview {
                    authorization: Some("Bearer reader-token-for-dashboard-evidence".into()),
                    query: String::new(),
                },
                now,
            )
            .await
        }
    };
    let response = request(NOW).await;
    assert_eq!(response.status, 200);
    let versions = |response: ApiResponse| {
        response.body["monitors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["id"].as_str().unwrap().to_string(),
                    row["version"].clone(),
                )
            })
            .collect::<std::collections::HashMap<_, _>>()
    };
    let first = versions(response);
    assert_eq!(first["sfs-web"], json!(null));
    assert_eq!(
        first["sfs-btcpay"],
        json!({
            "installed": "2.4.2",
            "latest": "v2.5.0",
            "releaseUrl": "https://github.com/btcpayserver/btcpayserver/releases/tag/v2.5.0",
            "releaseStale": false,
            "updateAvailable": true,
        })
    );
    assert_eq!(first["sfs-alby-hub"]["installed"], "1.2.0");
    assert_eq!(first["sfs-alby-hub"]["latest"], "v1.3.0");
    assert_eq!(first["sfs-alby-hub"]["releaseStale"], true);
    assert!(first["sfs-alby-hub"]["updateAvailable"].is_null());

    sql.execute(
        "UPDATE monitor_state SET observed_version = '2.5.0' WHERE monitor_id = 'sfs-btcpay'",
        [],
    )
    .unwrap();
    let upgraded = versions(request(NOW).await);
    assert_eq!(upgraded["sfs-btcpay"]["updateAvailable"], false);
    let expired = versions(request(NOW + 2 * 3_600_000).await);
    assert_eq!(expired["sfs-btcpay"]["releaseStale"], true);
    assert!(expired["sfs-btcpay"]["updateAvailable"].is_null());

    sql.execute(
        "DELETE FROM monitor_state WHERE monitor_id = 'sfs-btcpay'",
        [],
    )
    .unwrap();
    let unobserved = versions(request(NOW).await);
    assert!(unobserved["sfs-btcpay"]["installed"].is_null());
    assert_eq!(unobserved["sfs-btcpay"]["latest"], "v2.5.0");
    assert!(unobserved["sfs-btcpay"]["updateAvailable"].is_null());

    drop(sql);
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

fn insert(sql: &Connection) {
    sql.execute(
        "INSERT INTO scheduler_runs (job_name, last_started_at, last_finished_at, last_success_at, last_error)
         VALUES ('checks', ?1, ?1, ?1, NULL)",
        [NOW - 30_000],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO check_history (monitor_id, checked_at, status, latency_ms, error_class, catalog_revision)
         VALUES ('sfs-web', ?1, 'down', 900, 'timeout', 4)",
        [NOW - 60_000],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO incidents (
            id, monitor_id, project_id, status, kind, severity, opened_at, open_reason, updated_at, catalog_revision
         ) VALUES ('inc_web', 'sfs-web', 'smartflowsocial', 'open', 'outage', 'critical', ?1, 'connection timed out', ?1, 4)",
        [NOW - 60_000],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO catalog_revisions (id, document, hash, author, created_at)
         VALUES (4, '{}', 'abc', 'test', 1)",
        [],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO catalog_head (singleton, revision_id, generation) VALUES (1, 4, 1)",
        [],
    )
    .unwrap();
    for (id, destination, state, message, push, at) in [
        (
            "alt_published",
            "marmot",
            "relay_accepted",
            Some("published"),
            Some("push_trigger_accepted"),
            NOW - 50_000,
        ),
        (
            "alt_failed",
            "webhook",
            "failed",
            Some("rejected"),
            None,
            NOW - 40_000,
        ),
    ] {
        sql.execute(
            "INSERT INTO alert_outbox (
                id, alert_class, incident_id, monitor_id, project_id, dedupe_key, destination,
                severity, state, payload_text, attempt_count, next_attempt_at, created_at, updated_at,
                message_state, push_state
             ) VALUES (?1, 'outage', 'inc_web', 'sfs-web', 'smartflowsocial', ?1, ?2,
                'critical', ?3, 'fixture', 1, ?4, ?4, ?4, ?5, ?6)",
            rusqlite::params![id, destination, state, at, message, push],
        )
        .unwrap();
    }
}

#[tokio::test]
async fn the_dashboard_reads_scheduler_cause_and_delivery_words() {
    let dir = std::env::temp_dir().join(format!("watchdog-dashboard-{}", uuid::Uuid::new_v4()));
    let file = dir.join("test.sqlite");
    let store = SqliteStore::open(&file).unwrap();
    let sql = Connection::open(&file).unwrap();
    insert(&sql);
    let request = |api| {
        let store = &store;
        async move {
            handle(
                &Engine {
                    store,
                    settings: &load_settings(get),
                    get: &get,
                    notifier: &Quiet,
                    clock: &ManualClock::new(NOW),
                },
                api,
                NOW,
            )
            .await
        }
    };
    let overview = request(ApiRequest::MonitorsOverview {
        authorization: Some(format!("Bearer {OPERATOR}")),
        query: String::new(),
    })
    .await;
    assert_eq!(overview.status, 200);
    assert_eq!(overview.body["scheduler"]["state"], "fresh");
    assert_eq!(overview.body["scheduler"]["catalogRevision"], 4);
    assert_eq!(overview.body["scheduler"]["headRevision"], 4);
    assert!(overview.body["scheduler"]["successAt"].is_number());

    let incidents = request(ApiRequest::Incidents {
        authorization: Some(format!("Bearer {OPERATOR}")),
        query: "status=open&limit=10".into(),
    })
    .await;
    assert_eq!(incidents.status, 200);
    let incident = &incidents.body["incidents"][0];
    assert_eq!(incident["openReason"], "connection timed out");
    assert_eq!(incident["errorClass"], "timeout");
    assert_eq!(incident["catalogRevision"], 4);

    let evidence = request(ApiRequest::DeliveryEvidence {
        authorization: Some(format!("Bearer {OPERATOR}")),
    })
    .await;
    assert_eq!(evidence.status, 200);
    let deliveries = evidence.body["deliveries"].as_array().unwrap();
    let published = deliveries
        .iter()
        .find(|row| row["id"] == "alt_published")
        .unwrap();
    assert_eq!(
        published["words"],
        json!(["published", "push_trigger_accepted"])
    );
    let failed = deliveries
        .iter()
        .find(|row| row["id"] == "alt_failed")
        .unwrap();
    assert_eq!(failed["words"], json!(["failed", "dead_letter"]));

    let reader = request(ApiRequest::DeliveryEvidence {
        authorization: Some("Bearer reader-token-for-dashboard-evidence".into()),
    })
    .await;
    assert_eq!(reader.status, 401);

    drop(sql);
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}
