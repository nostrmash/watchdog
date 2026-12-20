//! Representative operator responses keep the keys in
//! `docs/operator-api-contract.json`. Extra keys are allowed. A missing
//! required key is contract drift.

use rusqlite::Connection;
use serde_json::Value;
use watchdog_core::clock::ManualClock;
use watchdog_core::settings::load_settings;
use watchdog_engine::{handle, monitor_diagnostics, ApiRequest, DeliveryOutcome, Engine, Notifier};
use watchdog_store::{OutboxRow, SqliteStore};

const NOW: i64 = 1_700_000_000_000;
const OPERATOR: &str = "operator-token-for-contract-drift";
const CONTRACT: &str = include_str!("../../../docs/operator-api-contract.json");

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
        "STATUS_READ_TOKEN" => "reader-token-for-contract-drift-0001".into(),
        _ => String::new(),
    }
}

fn contract() -> Value {
    serde_json::from_str(CONTRACT).expect("operator API contract")
}

fn required<'a>(value: &'a Value, path: &[&str]) -> &'a Vec<Value> {
    let mut current = value;
    for key in path {
        current = &current[*key];
    }
    current
        .as_array()
        .unwrap_or_else(|| panic!("contract path {path:?} is not a list"))
}

fn assert_keys(value: &Value, keys: &[Value], label: &str) {
    let object = value
        .as_object()
        .unwrap_or_else(|| panic!("{label} is not an object: {value}"));
    for key in keys {
        let key = key.as_str().expect("contract key");
        assert!(
            object.contains_key(key),
            "{label} is missing required key {key}: {value}"
        );
    }
}

fn insert(sql: &Connection) {
    sql.execute(
        "INSERT INTO scheduler_runs (job_name, last_started_at, last_finished_at, last_success_at, last_error)
         VALUES ('checks', ?1, ?1, ?1, NULL)",
        [NOW - 30_000],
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
        "INSERT INTO alert_outbox (
            id, alert_class, incident_id, monitor_id, project_id, dedupe_key, destination,
            severity, state, payload_text, attempt_count, next_attempt_at, created_at, updated_at,
            message_state, push_state, last_error
         ) VALUES ('alt_failed', 'outage', 'inc_web', 'sfs-web', 'smartflowsocial', 'alt_failed', 'webhook',
            'critical', 'failed', 'fixture', 1, ?1, ?1, ?1, 'rejected', NULL, 'relay timeout')",
        [NOW - 40_000],
    )
    .unwrap();
}

#[tokio::test]
async fn operator_responses_keep_the_documented_contract_keys() {
    let spec = contract();
    let dir = std::env::temp_dir().join(format!("watchdog-contract-{}", uuid::Uuid::new_v4()));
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
    assert_keys(
        &overview.body,
        required(&spec, &["overview", "required"]),
        "overview",
    );
    assert_keys(
        &overview.body["scheduler"],
        required(&spec, &["overview", "schedulerRequired"]),
        "overview.scheduler",
    );
    assert_keys(
        &overview.body["projects"][0],
        required(&spec, &["overview", "projectRequired"]),
        "overview.projects[0]",
    );
    assert_keys(
        &overview.body["monitors"][0],
        required(&spec, &["overview", "monitorRequired"]),
        "overview.monitors[0]",
    );
    assert!(overview.body.get("firstDay").is_none());
    assert!(overview.body["monitors"][0].get("dailyUptime").is_none());

    let daily = request(ApiRequest::MonitorsOverview {
        authorization: Some(format!("Bearer {OPERATOR}")),
        query: "days=90".into(),
    })
    .await;
    assert_eq!(daily.status, 200);
    assert_keys(
        &daily.body,
        required(&spec, &["overviewDays", "required"]),
        "overview?days=90",
    );
    assert_keys(
        &daily.body["monitors"][0],
        required(&spec, &["overviewDays", "monitorRequired"]),
        "overview?days=90 monitors[0]",
    );

    let incidents = request(ApiRequest::Incidents {
        authorization: Some(format!("Bearer {OPERATOR}")),
        query: "status=open&limit=10".into(),
    })
    .await;
    assert_eq!(incidents.status, 200);
    assert_keys(
        &incidents.body,
        required(&spec, &["incidents", "required"]),
        "incidents",
    );
    assert_keys(
        &incidents.body["incidents"][0],
        required(&spec, &["incidents", "rowRequired"]),
        "incidents[0]",
    );

    let failed = request(ApiRequest::FailedOutbox {
        authorization: Some(format!("Bearer {OPERATOR}")),
        dismissed: false,
    })
    .await;
    assert_eq!(failed.status, 200);
    assert_keys(
        &failed.body,
        required(&spec, &["failedAlerts", "required"]),
        "failed alerts",
    );
    assert_keys(
        &failed.body["alerts"][0],
        required(&spec, &["failedAlerts", "rowRequired"]),
        "failed alerts[0]",
    );

    let deliveries = request(ApiRequest::DeliveryEvidence {
        authorization: Some(format!("Bearer {OPERATOR}")),
    })
    .await;
    assert_eq!(deliveries.status, 200);
    assert_keys(
        &deliveries.body,
        required(&spec, &["deliveries", "required"]),
        "deliveries",
    );
    assert_keys(
        &deliveries.body["deliveries"][0],
        required(&spec, &["deliveries", "rowRequired"]),
        "deliveries[0]",
    );

    let diagnostics = monitor_diagnostics(&load_settings(get), &get, &[]);
    assert_keys(
        &diagnostics,
        required(&spec, &["diagnostics", "required"]),
        "diagnostics",
    );
    assert_keys(
        &diagnostics["monitors"][0],
        required(&spec, &["diagnostics", "rowRequired"]),
        "diagnostics.monitors[0]",
    );

    drop(sql);
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}
