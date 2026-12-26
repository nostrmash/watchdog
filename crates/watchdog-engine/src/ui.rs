//! The operator dashboard, the guided setup page and the public status page.
//! Setup and status keep their style and script inline. The dashboard loads
//! the compiled React console from same-origin hashed files. Nothing is
//! loaded from another origin.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};
use watchdog_core::catalog::{monitors, projects};
use watchdog_core::crypto::{operator_authorized, sha256_base64};
use watchdog_core::domain::{MonitorDefinition, MonitorStatus, VendorId};
use watchdog_core::redact::safe_version;
use watchdog_core::security_feed::official_github_url;
use watchdog_core::semver::update_available;
use watchdog_core::settings::Settings;
use watchdog_store::sql::history::day_of;
use watchdog_store::{CheckTotals, DayTotals, MonitorGauge, MonitorVersion, OperationalStore};

use crate::history_api::{query_number, rounded_uptime, DAY_MS};
use crate::http_api::{authorize, json_response, ApiResponse};
use crate::maintenance_api::{window_json, MAX_LIVE_WINDOWS};
use crate::updates::FEED_FRESH_MS;

const STYLE: &str = include_str!("ui/app.css");
const CORE: &str = concat!(
    include_str!("ui/logic.js"),
    "\n",
    include_str!("ui/core.js")
);
const STATUS_SCRIPT: &str = include_str!("ui/status.js");
const SETUP_SCRIPT: &str = include_str!("ui/setup.js");
/// Operator views. The compiled console is what the dashboard serves. These
/// sources are checked so a wording regression is caught before minification.
#[cfg(test)]
const CONSOLE_SOURCE: &str = concat!(
    include_str!("../../../frontend/src/console/pieces.tsx"),
    include_str!("../../../frontend/src/console/overview.tsx"),
    include_str!("../../../frontend/src/console/incidents.tsx"),
    include_str!("../../../frontend/src/console/notifications.tsx"),
    include_str!("../../../frontend/src/console/store.tsx"),
    include_str!("../../../frontend/src/model/model.ts"),
);
const THEME_BOOT: &str = r#"(function(){try{var p=localStorage.getItem("watchdog.theme");if(p!=="light"&&p!=="dark")p="system";document.documentElement.setAttribute("data-theme",p);document.documentElement.style.colorScheme=p==="system"?"light dark":p;}catch(e){}})();"#;

include!(concat!(env!("OUT_DIR"), "/console_embed.rs"));

const GEIST: &[u8] = include_bytes!("../ui-assets/v1/geist.woff2");
const GEIST_MONO: &[u8] = include_bytes!("../ui-assets/v1/geist-mono.woff2");
const LOCKUP_DARK: &[u8] = include_bytes!("../ui-assets/v1/lockup-dark.svg");
const LOCKUP_LIGHT: &[u8] = include_bytes!("../ui-assets/v1/lockup-light.svg");
const COMPACT_DARK: &[u8] = include_bytes!("../ui-assets/v1/compact-dark.svg");
const COMPACT_LIGHT: &[u8] = include_bytes!("../ui-assets/v1/compact-light.svg");
const MARK_DARK: &[u8] = include_bytes!("../ui-assets/v1/mark-dark.svg");
const MARK_LIGHT: &[u8] = include_bytes!("../ui-assets/v1/mark-light.svg");
const FAVICON_SVG: &[u8] = include_bytes!("../ui-assets/favicon/favicon.svg");
const FAVICON_DARK_SVG: &[u8] = include_bytes!("../ui-assets/favicon/favicon-dark.svg");
const FAVICON_LIGHT_SVG: &[u8] = include_bytes!("../ui-assets/favicon/favicon-light.svg");
const FAVICON_ICO: &[u8] = include_bytes!("../ui-assets/favicon/favicon.ico");
const FAVICON_DARK_ICO: &[u8] = include_bytes!("../ui-assets/favicon/favicon-dark.ico");
const FAVICON_LIGHT_ICO: &[u8] = include_bytes!("../ui-assets/favicon/favicon-light.ico");
const APPLE_TOUCH: &[u8] = include_bytes!("../ui-assets/favicon/apple-touch-icon.png");

/// The `content-type` of both pages.
pub const HTML_CONTENT_TYPE: &str = "text/html; charset=utf-8";

/// The days of daily uptime the pages draw, today included.
pub const DAILY_DAYS: i64 = 90;

/// How long the public status answer may be reused, in milliseconds.
pub const PUBLIC_STATUS_TTL_MS: i64 = 30_000;

/// The uptime windows of the overview, in days.
const WINDOWS: [(&str, i64); 3] = [("7d", 7), ("30d", 30), ("90d", 90)];

/// One of the two embedded pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// `/dashboard`, for an operator who holds a token.
    Dashboard,
    /// `/setup`, the guided project form. It uses the same operator token.
    Setup,
    /// `/status`, for anyone.
    Status,
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// The policy both pages are served under. Only the embedded style and script
/// run, named by their hashes, and the page may call only its own origin.
fn page_script(view: &str) -> &'static str {
    if view == "public" {
        STATUS_SCRIPT
    } else {
        SETUP_SCRIPT
    }
}

fn content_security_policy(view: &str) -> String {
    if view == "operator" {
        return format!(
            "default-src 'none'; script-src 'sha256-{}' 'self'; style-src 'self'; \
             connect-src 'self'; img-src 'self' data:; font-src 'self'; base-uri 'none'; \
             form-action 'none'; frame-ancestors 'none'",
            sha256_base64(THEME_BOOT.as_bytes()),
        );
    }
    format!(
        "default-src 'none'; script-src 'sha256-{}' 'sha256-{}' 'sha256-{}'; style-src 'sha256-{}'; \
         connect-src 'self'; img-src 'self' data:; font-src 'self'; base-uri 'none'; \
         form-action 'none'; frame-ancestors 'none'",
        sha256_base64(THEME_BOOT.as_bytes()),
        sha256_base64(CORE.as_bytes()),
        sha256_base64(page_script(view).as_bytes()),
        sha256_base64(STYLE.as_bytes()),
    )
}

fn dashboard_document() -> String {
    let mut styles = format!("<link rel=\"stylesheet\" href=\"{CONSOLE_STYLE}\">");
    for href in CONSOLE_STYLES.iter().skip(1) {
        styles.push('\n');
        styles.push_str(&format!("<link rel=\"stylesheet\" href=\"{href}\">"));
    }
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"color-scheme\" content=\"light dark\">\n\
         <meta name=\"robots\" content=\"noindex\">\n\
         <title>Watchdog</title>\n\
         <link rel=\"icon\" href=\"/favicon.svg\" type=\"image/svg+xml\">\n\
         <link rel=\"icon\" href=\"/favicon.ico\" sizes=\"any\">\n\
         <link rel=\"apple-touch-icon\" href=\"/apple-touch-icon.png\">\n\
         <script>{THEME_BOOT}</script>\n\
         {styles}\n</head>\n\
         <body data-view=\"operator\">\n\
         <noscript><p class=\"notice warn\">This page needs JavaScript.</p></noscript>\n\
         <div id=\"app\"></div>\n\
         <script type=\"module\" src=\"{CONSOLE_SCRIPT}\"></script>\n</body>\n</html>\n",
    )
}

fn document(title: &str, view: &str, indexed: bool) -> String {
    let robots = if indexed {
        ""
    } else {
        "<meta name=\"robots\" content=\"noindex\">\n"
    };
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"color-scheme\" content=\"light dark\">\n{robots}\
         <title>{title}</title>\n\
         <link rel=\"icon\" href=\"/favicon.svg\" type=\"image/svg+xml\">\n\
         <link rel=\"icon\" href=\"/favicon.ico\" sizes=\"any\">\n\
         <link rel=\"apple-touch-icon\" href=\"/apple-touch-icon.png\">\n\
         <script>{THEME_BOOT}</script>\n\
         <style>{STYLE}</style>\n</head>\n<body data-view=\"{view}\">\n\
         <noscript><p class=\"notice warn\">This page needs JavaScript.</p></noscript>\n\
         <div id=\"app\"></div>\n<script>{CORE}</script>\n<script>{script}</script>\n</body>\n</html>\n",
        script = page_script(view),
        title = escape_html(title),
    )
}

fn asset_headers(content_type: &'static str, cache: &'static str) -> Vec<(&'static str, String)> {
    vec![
        ("content-security-policy", "default-src 'none'".to_string()),
        ("x-content-type-options", "nosniff".to_string()),
        ("referrer-policy", "no-referrer".to_string()),
        ("cache-control", cache.to_string()),
        ("content-type", content_type.to_string()),
    ]
}

fn asset_response(bytes: &[u8], content_type: &'static str, cache: &'static str) -> ApiResponse {
    ApiResponse {
        status: 200,
        body: Value::Null,
        body_bytes: bytes.to_vec(),
        signature: None,
        content_type,
        headers: asset_headers(content_type, cache)
            .into_iter()
            .filter(|(name, _)| *name != "content-type")
            .collect(),
    }
}

/// An allowlisted runtime asset. Unknown paths are not files on disk.
pub fn asset(path: &str) -> Option<ApiResponse> {
    const IMMUTABLE: &str = "public, max-age=31536000, immutable";
    const DAY: &str = "public, max-age=86400";
    let (bytes, content_type, cache) = match path {
        "/assets/v1/geist.woff2" => (GEIST, "font/woff2", IMMUTABLE),
        "/assets/v1/geist-mono.woff2" => (GEIST_MONO, "font/woff2", IMMUTABLE),
        "/assets/v1/lockup-dark.svg" => (LOCKUP_DARK, "image/svg+xml", IMMUTABLE),
        "/assets/v1/lockup-light.svg" => (LOCKUP_LIGHT, "image/svg+xml", IMMUTABLE),
        "/assets/v1/compact-dark.svg" => (COMPACT_DARK, "image/svg+xml", IMMUTABLE),
        "/assets/v1/compact-light.svg" => (COMPACT_LIGHT, "image/svg+xml", IMMUTABLE),
        "/assets/v1/mark-dark.svg" => (MARK_DARK, "image/svg+xml", IMMUTABLE),
        "/assets/v1/mark-light.svg" => (MARK_LIGHT, "image/svg+xml", IMMUTABLE),
        "/favicon.svg" => (FAVICON_SVG, "image/svg+xml", DAY),
        "/favicon-dark.svg" => (FAVICON_DARK_SVG, "image/svg+xml", DAY),
        "/favicon-light.svg" => (FAVICON_LIGHT_SVG, "image/svg+xml", DAY),
        "/favicon.ico" => (FAVICON_ICO, "image/x-icon", DAY),
        "/favicon-dark.ico" => (FAVICON_DARK_ICO, "image/x-icon", DAY),
        "/favicon-light.ico" => (FAVICON_LIGHT_ICO, "image/x-icon", DAY),
        "/apple-touch-icon.png" => (APPLE_TOUCH, "image/png", DAY),
        _ => {
            let asset = CONSOLE_ASSETS.iter().find(|asset| asset.path == path)?;
            return Some(asset_response(asset.bytes, asset.content_type, IMMUTABLE));
        }
    };
    Some(asset_response(bytes, content_type, cache))
}

/// Assets are served only while a browser page is enabled.
pub fn asset_for(settings: &Settings, path: &str) -> ApiResponse {
    if !settings.dashboard && !settings.public_status_page {
        return json_response(404, json!({"error": "not_found"}));
    }
    asset(path).unwrap_or_else(|| json_response(404, json!({"error": "not_found"})))
}

/// The HTML of one page, or 404 when the deployment has turned it off.
pub fn page(settings: &Settings, page: Page) -> ApiResponse {
    let (enabled, view, html) = match page {
        Page::Dashboard => (settings.dashboard, "operator", dashboard_document()),
        Page::Setup => (
            settings.dashboard,
            "setup",
            document("Watchdog setup", "setup", false),
        ),
        Page::Status => (
            settings.public_status_page,
            "public",
            document(&settings.public_status_title, "public", true),
        ),
    };
    if !enabled {
        return json_response(404, json!({"error": "not_found"}));
    }
    ApiResponse {
        status: 200,
        body: Value::Null,
        body_bytes: html.into_bytes(),
        signature: None,
        content_type: HTML_CONTENT_TYPE,
        headers: vec![
            ("content-security-policy", content_security_policy(view)),
            ("x-content-type-options", "nosniff".to_string()),
            ("x-frame-options", "DENY".to_string()),
            ("referrer-policy", "no-referrer".to_string()),
            ("cache-control", "no-cache".to_string()),
        ],
    }
}

/// Daily totals by monitor, for the days from `first_day`.
struct Daily {
    first_day: i64,
    by_monitor: HashMap<String, HashMap<i64, CheckTotals>>,
}

impl Daily {
    fn new(now: i64, rows: Vec<(String, DayTotals)>) -> Self {
        let mut by_monitor: HashMap<String, HashMap<i64, CheckTotals>> = HashMap::new();
        for (monitor_id, day) in rows {
            by_monitor
                .entry(monitor_id)
                .or_default()
                .insert(day.day, day.totals);
        }
        Self {
            first_day: day_of(now) - (DAILY_DAYS - 1) * DAY_MS,
            by_monitor,
        }
    }

    /// One uptime ratio per day, oldest first, `null` where nothing conclusive
    /// was recorded.
    fn uptime_by_day(&self, monitor_id: &str) -> Vec<Value> {
        let days = self.by_monitor.get(monitor_id);
        (0..DAILY_DAYS)
            .map(|index| {
                let day = self.first_day + index * DAY_MS;
                json!(days
                    .and_then(|days| days.get(&day))
                    .and_then(rounded_uptime))
            })
            .collect()
    }

    /// The uptime over each window, summed from whole UTC days.
    fn windows(&self, monitor_id: &str) -> Value {
        let last_day = self.first_day + (DAILY_DAYS - 1) * DAY_MS;
        let mut windows = serde_json::Map::new();
        for (name, length) in WINDOWS {
            let first = last_day - (length - 1) * DAY_MS;
            let mut sum = CheckTotals::default();
            if let Some(days) = self.by_monitor.get(monitor_id) {
                for (_, totals) in days.iter().filter(|(day, _)| **day >= first) {
                    sum.add(totals);
                }
            }
            windows.insert(name.to_string(), json!(rounded_uptime(&sum)));
        }
        Value::Object(windows)
    }
}

/// Whether the stored result is older than the monitor's schedule allows, by
/// the rule `/v1/status` uses.
fn stale(
    settings: &Settings,
    monitor: &MonitorDefinition,
    gauge: Option<&MonitorGauge>,
    now: i64,
) -> bool {
    let limit = settings
        .scheduler_stale_seconds
        .max(monitor.interval_seconds.saturating_mul(3));
    gauge
        .and_then(|gauge| gauge.last_check_at)
        .is_none_or(|at| now - at > limit * 1000)
}

/// The same scheduler words `/readyz` uses, plus the catalog revision a check recorded.
fn scheduler_json(
    settings: &Settings,
    report: &watchdog_store::SchedulerReport,
    head_revision: i64,
    now: i64,
) -> Value {
    let state = if !settings.enabled {
        "idle"
    } else if let Some(at) = report.success_at {
        if now.saturating_sub(at) <= settings.scheduler_stale_seconds.saturating_mul(1000) {
            "fresh"
        } else {
            "stale"
        }
    } else {
        "uninitialized"
    };
    json!({
        "state": state,
        "successAt": report.success_at,
        "error": report.error,
        "catalogRevision": report.ran_revision,
        "headRevision": (head_revision > 0).then_some(head_revision),
    })
}

fn version_json(row: Option<&MonitorVersion>, vendor: VendorId, now: i64) -> Value {
    let installed = safe_version(row.and_then(|row| row.installed.as_deref()));
    let release = row.filter(|row| row.vendor.as_deref().is_none_or(|id| id == vendor.as_str()));
    let latest = safe_version(release.and_then(|row| row.latest.as_deref()));
    let release_url = latest.as_ref().and_then(|_| {
        release
            .and_then(|row| row.latest_url.as_deref())
            .and_then(official_github_url)
    });
    let current = release.is_some_and(|row| {
        !row.releases_stale
            && row
                .releases_checked_at
                .is_some_and(|at| now.saturating_sub(at) <= FEED_FRESH_MS)
    });
    let update = if current {
        installed
            .as_deref()
            .zip(latest.as_deref())
            .and_then(|(installed, latest)| update_available(installed, latest))
    } else {
        None
    };
    json!({
        "installed": installed,
        "latest": latest,
        "releaseUrl": release_url,
        "releaseStale": latest.is_some() && !current,
        "updateAvailable": update,
    })
}

/// Every monitor of the catalog with its stored state. `?days=90` adds the
/// daily uptime, which costs one more read of up to ninety rows a monitor.
pub(crate) async fn overview<S: OperationalStore>(
    store: &S,
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    authorization: Option<&str>,
    query: &str,
    now: i64,
) -> ApiResponse {
    if let Some(denied) = authorize(get, authorization, true) {
        return denied;
    }
    let with_days = match query_number(query, "days") {
        Ok(None | Some(0)) => false,
        Ok(Some(DAILY_DAYS)) => true,
        _ => return json_response(400, json!({"error": "invalid_query"})),
    };
    let (Ok(gauges), Ok(windows), Ok(scheduler), Ok(fence), Ok(versions)) = (
        store.monitor_gauges().await,
        store.list_maintenance(now, MAX_LIVE_WINDOWS).await,
        store.scheduler_report().await,
        store.catalog_fence().await,
        store.monitor_versions().await,
    ) else {
        return json_response(503, json!({"error": "monitors_unavailable"}));
    };
    // The window a monitor is inside now. Of two, the one that ends last.
    let active = |monitor_id: &str| {
        windows
            .iter()
            .filter(|window| {
                window.monitor_id == monitor_id && window.starts_at <= now && now < window.ends_at
            })
            .max_by_key(|window| window.ends_at)
    };
    let daily = if with_days {
        let first_day = day_of(now) - (DAILY_DAYS - 1) * DAY_MS;
        match store.all_daily_totals(first_day).await {
            Ok(rows) => Some(Daily::new(now, rows)),
            Err(_) => return json_response(503, json!({"error": "history_unavailable"})),
        }
    } else {
        None
    };
    let definitions = monitors();
    let mut vendors = Vec::new();
    for monitor in &definitions {
        match store.read_vendor(monitor.id.as_ref()).await {
            Ok(row) => vendors.push(row),
            Err(_) => return json_response(503, json!({"error": "monitors_unavailable"})),
        }
    }
    let monitors: Vec<Value> = definitions
        .iter()
        .map(|monitor| {
            let enabled = get(&monitor.enable_var) == "true";
            let gauge = gauges.iter().find(|gauge| gauge.monitor_id == monitor.id);
            let status = if !enabled {
                "disabled"
            } else {
                gauge
                    .and_then(|gauge| MonitorStatus::parse(&gauge.status))
                    .map_or("unknown", MonitorStatus::as_str)
            };
            let mut value = json!({
                "id": monitor.id,
                "projectId": monitor.project_id,
                "name": monitor.display_name,
                "kind": monitor.kind.as_str(),
                "severity": monitor.severity.as_str(),
                "intervalSeconds": monitor.interval_seconds,
                "enabled": enabled,
                "public": monitor.public,
                "status": status,
                "maintenance": active(&monitor.id).map(|window| window_json(window, now)),
                "stale": enabled
                    && active(&monitor.id).is_none()
                    && stale(settings, monitor, gauge, now),
                "lastCheckAt": gauge.and_then(|gauge| gauge.last_check_at),
                "lastSuccessAt": gauge.and_then(|gauge| gauge.last_success_at),
                "latencyMs": gauge.and_then(|gauge| gauge.last_latency_ms),
                "consecutiveFailures": gauge.map_or(0, |gauge| gauge.consecutive_failures),
                "errorClass": gauge.and_then(|gauge| gauge.last_error_class.as_deref()),
                "security": vendors.iter().find_map(|row| {
                    let row = row.as_ref()?;
                    (row.monitor_id == monitor.id.as_ref()).then(|| json!({
                        "coverage": row.coverage,
                        "errorCode": row.error_code,
                        "vendor": row.vendor,
                        "attemptedAt": row.attempted_at,
                        "succeededAt": row.succeeded_at,
                        "advisoriesCheckedAt": row.advisories_checked_at,
                        "releasesCheckedAt": row.releases_checked_at,
                        "advisoriesStale": row.advisories_stale,
                        "releasesStale": row.releases_stale,
                        "advisoriesState": row.advisories_state,
                        "releasesState": row.releases_state,
                        "consecutiveFailures": row.consecutive_failures,
                    }))
                }),
            });
            if let Some(vendor) = monitor.version_vendor {
                let version = versions.iter().find(|row| row.monitor_id == monitor.id);
                value["version"] = version_json(version, vendor, now);
            }
            if let Some(daily) = &daily {
                value["uptime"] = daily.windows(&monitor.id);
                value["dailyUptime"] = json!(daily.uptime_by_day(&monitor.id));
            }
            value
        })
        .collect();
    let projects: Vec<Value> = projects()
        .iter()
        .map(|project| json!({"id": project.id, "name": project.display_name}))
        .collect();
    let mut body = json!({
        "generatedAt": now,
        // The page asks for incidents and failed alerts only with this token.
        "operator": operator_authorized(authorization.unwrap_or(""), &get("OPERATOR_TOKEN")),
        "monitoringEnabled": settings.enabled,
        "alertsEnabled": settings.alerts_enabled,
        "recording": settings.check_history,
        "scheduler": scheduler_json(settings, &scheduler, fence.revision_id, now),
        "projects": projects,
        "monitors": monitors,
        "maintenanceWindows": windows
            .iter()
            .map(|window| window_json(window, now))
            .collect::<Vec<_>>(),
    });
    if let Some(daily) = &daily {
        body["firstDay"] = json!(daily.first_day);
    }
    let mut response = json_response(200, body);
    response
        .headers
        .push(("cache-control", "no-store".to_string()));
    response
}

/// What a visitor is told about one monitor.
fn public_state(
    settings: &Settings,
    monitor: &MonitorDefinition,
    gauge: Option<&MonitorGauge>,
    in_maintenance: bool,
    now: i64,
) -> &'static str {
    if !settings.enabled {
        return "unknown";
    }
    if in_maintenance {
        return "maintenance";
    }
    if stale(settings, monitor, gauge, now) {
        return "unknown";
    }
    match gauge.and_then(|gauge| MonitorStatus::parse(&gauge.status)) {
        Some(MonitorStatus::Healthy) => "operational",
        Some(MonitorStatus::Degraded) => "degraded",
        Some(MonitorStatus::Down) => "outage",
        Some(MonitorStatus::Unknown | MonitorStatus::Misconfigured) | None => "unknown",
    }
}

/// The public status: the enabled monitors the catalog marks `public`, by
/// name, with their state and daily uptime. It carries no monitor id, URL,
/// error or incident text. It answers 404 unless `PUBLIC_STATUS_PAGE` is on.
pub(crate) async fn public_status<S: OperationalStore>(
    store: &S,
    settings: &Settings,
    get: &impl Fn(&str) -> String,
    now: i64,
) -> ApiResponse {
    if !settings.public_status_page {
        return json_response(404, json!({"error": "not_found"}));
    }
    let published: Vec<MonitorDefinition> = monitors()
        .into_iter()
        .filter(|monitor| monitor.public && get(&monitor.enable_var) == "true")
        .collect();
    let first_day = day_of(now) - (DAILY_DAYS - 1) * DAY_MS;
    let (gauges, daily, paused) = if published.is_empty() {
        (Vec::new(), Daily::new(now, Vec::new()), Vec::new())
    } else {
        let (Ok(gauges), Ok(rows), Ok(paused)) = (
            store.monitor_gauges().await,
            store.all_daily_totals(first_day).await,
            store.monitors_in_maintenance(now).await,
        ) else {
            return json_response(503, json!({"error": "status_unavailable"}));
        };
        (gauges, Daily::new(now, rows), paused)
    };
    let mut worst = if published.is_empty() {
        "unknown"
    } else {
        "operational"
    };
    let rank = |state: &str| match state {
        "outage" => 4,
        "degraded" => 3,
        "unknown" => 2,
        "maintenance" => 1,
        _ => 0,
    };
    let mut groups = Vec::new();
    for project in projects() {
        let services: Vec<Value> = published
            .iter()
            .filter(|monitor| monitor.project_id == project.id)
            .map(|monitor| {
                let gauge = gauges.iter().find(|gauge| gauge.monitor_id == monitor.id);
                let in_maintenance = paused.iter().any(|id| id == monitor.id);
                let state = public_state(settings, monitor, gauge, in_maintenance, now);
                if rank(state) > rank(worst) {
                    worst = state;
                }
                json!({
                    "name": monitor.display_name,
                    "status": state,
                    "uptime": daily.windows(&monitor.id),
                    "dailyUptime": daily.uptime_by_day(&monitor.id),
                })
            })
            .collect();
        if !services.is_empty() {
            groups.push(json!({"name": project.display_name, "monitors": services}));
        }
    }
    let mut response = json_response(
        200,
        json!({
            "title": settings.public_status_title,
            "generatedAt": now,
            "status": worst,
            "firstDay": first_day,
            "groups": groups,
        }),
    );
    response.headers.push((
        "cache-control",
        format!("public, max-age={}", PUBLIC_STATUS_TTL_MS / 1000),
    ));
    response
        .headers
        .push(("x-content-type-options", "nosniff".to_string()));
    response
}

/// The last public status answer, kept by a runtime so that a burst of
/// anonymous requests reads the store once in `PUBLIC_STATUS_TTL_MS`.
#[derive(Default)]
pub struct PublicStatusCache(Mutex<Option<(i64, ApiResponse)>>);

impl PublicStatusCache {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// The stored answer, when it was made within the reuse time before `now`.
    pub fn fresh(&self, now: i64) -> Option<ApiResponse> {
        let slot = self.0.lock().ok()?;
        let (stored_at, response) = slot.as_ref()?;
        (0..PUBLIC_STATUS_TTL_MS)
            .contains(&(now - stored_at))
            .then(|| response.clone())
    }

    /// Keeps a successful answer. Errors are never reused.
    pub fn store(&self, now: i64, response: &ApiResponse) {
        if response.status != 200 {
            return;
        }
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some((now, response.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use watchdog_core::settings::load_settings;

    fn settings(vars: &[(&str, &str)]) -> Settings {
        load_settings(|key| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.to_string())
                .unwrap_or_default()
        })
    }

    fn header<'a>(response: &'a ApiResponse, name: &str) -> &'a str {
        response
            .headers
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
            .unwrap_or_else(|| panic!("no {name} header"))
    }

    fn html(response: &ApiResponse) -> &str {
        std::str::from_utf8(&response.body_bytes).unwrap()
    }

    /// The text between the first `open` and the next `close`.
    fn between<'a>(text: &'a str, open: &str, close: &str) -> &'a str {
        let start = text.find(open).unwrap() + open.len();
        let end = start + text[start..].find(close).unwrap();
        &text[start..end]
    }

    #[test]
    fn the_dashboard_is_on_by_default_and_the_status_page_is_off() {
        let defaults = settings(&[]);
        assert_eq!(page(&defaults, Page::Dashboard).status, 200);
        let status = page(&defaults, Page::Status);
        assert_eq!(status.status, 404);
        assert_eq!(status.body["error"], "not_found");

        let switched = settings(&[
            ("DASHBOARD_ENABLED", "false"),
            ("PUBLIC_STATUS_PAGE", "true"),
        ]);
        assert_eq!(page(&switched, Page::Dashboard).status, 404);
        assert_eq!(page(&switched, Page::Status).status, 200);
    }

    #[test]
    fn the_policy_names_exactly_the_inline_style_and_script() {
        let response = page(&settings(&[]), Page::Dashboard);
        assert_eq!(response.content_type, HTML_CONTENT_TYPE);
        let text = html(&response);
        let policy = header(&response, "content-security-policy");
        let boot = between(text, "<script>", "</script>");
        assert_eq!(boot, THEME_BOOT);
        assert!(text.contains(CONSOLE_SCRIPT));
        assert!(text.contains(CONSOLE_STYLE));
        assert!(!text.contains("<style>"));
        assert!(policy.contains(&format!(
            "'sha256-{}'",
            sha256_base64(THEME_BOOT.as_bytes())
        )));
        assert!(policy.contains("script-src 'sha256-"));
        assert!(policy.contains("'self'"));
        assert!(policy.contains("style-src 'self'"));
        assert!(!html(&page(
            &settings(&[("PUBLIC_STATUS_PAGE", "true")]),
            Page::Status
        ))
        .contains("function navBar()"));
        let setup = page(&settings(&[]), Page::Setup);
        let setup_html = html(&setup);
        let setup_policy = header(&setup, "content-security-policy");
        let setup_style = between(setup_html, "<style>", "</style>");
        assert_eq!(setup_style, STYLE);
        assert!(setup_html.contains("function startSetup()"));
        assert!(!setup_html.contains("function navBar()"));
        assert!(setup_policy.contains(&format!(
            "'sha256-{}'",
            sha256_base64(SETUP_SCRIPT.as_bytes())
        )));
        assert!(setup_policy.contains(&format!(
            "style-src 'sha256-{}'",
            sha256_base64(STYLE.as_bytes())
        )));
        assert!(!html(&response).contains("function startSetup()"));
        assert!(policy.starts_with("default-src 'none'"));
        assert!(policy.contains("connect-src 'self'"));
        assert!(policy.contains("img-src 'self' data:"));
        assert!(policy.contains("font-src 'self'"));
        assert!(policy.contains("frame-ancestors 'none'"));
        assert!(!policy.contains("unsafe"));
        assert_eq!(header(&response, "x-content-type-options"), "nosniff");
        assert_eq!(header(&response, "x-frame-options"), "DENY");
        assert_eq!(header(&response, "referrer-policy"), "no-referrer");
    }

    #[test]
    fn the_operator_dashboard_uses_section_navigation() {
        assert!(CONSOLE_SOURCE.contains("export function navBar()"));
        assert!(CONSOLE_SOURCE.contains("export function postureSection("));
        assert!(CONSOLE_SOURCE.contains("export function attentionQueue("));
        assert!(CORE.contains("document.watchdogLogic"));
        assert!(CONSOLE_ASSETS
            .iter()
            .any(|asset| asset.path == CONSOLE_SCRIPT));
        assert!(!CONSOLE_SOURCE.contains("service is up"));
        assert!(CONSOLE_SOURCE.contains("export function operatorBanner("));
        assert!(CONSOLE_SOURCE.contains("export function incidentFilterChips("));
        assert!(CONSOLE_SOURCE.contains("location.hash = tab + suffix"));
        assert!(CONSOLE_SOURCE.contains(r#"className="nav""#));
        assert!(CONSOLE_SOURCE.contains("The scheduler has not completed a check cycle yet"));
        assert!(CONSOLE_SOURCE.contains("Incident evidence is unavailable"));
        assert!(CONSOLE_SOURCE.contains(
            "Running monitors are current. Incident and delivery evidence need the operator token."
        ));
        assert!(CONSOLE_SOURCE.contains("executed catalog revision differs"));
        assert!(CONSOLE_SOURCE.contains("Relay acceptance is not phone delivery"));
        assert!(CORE.contains("/assets/v1/"));
        assert!(STYLE.contains("Geist"));
    }

    #[test]
    fn the_page_is_self_contained() {
        // An inline block ends at the first closing tag, whatever the
        // language around it says.
        for script in [CORE, STATUS_SCRIPT, SETUP_SCRIPT] {
            assert!(!script.to_ascii_lowercase().contains("</script"));
        }
        assert!(!STYLE.to_ascii_lowercase().contains("</style"));
        let dashboard = html(&page(&settings(&[]), Page::Dashboard)).to_string();
        assert_eq!(dashboard.matches("<script").count(), 2);
        assert_eq!(dashboard.matches("<style").count(), 0);
        assert!(dashboard.contains(CONSOLE_SCRIPT));
        assert!(dashboard.contains(CONSOLE_STYLE));
        for response in [
            page(&settings(&[]), Page::Setup),
            page(&settings(&[("PUBLIC_STATUS_PAGE", "true")]), Page::Status),
        ] {
            let text = html(&response);
            assert_eq!(text.matches("<script").count(), 3);
            assert_eq!(text.matches("<style").count(), 1);
            // Nothing is fetched from another origin. Same-origin fonts and
            // icons are named by path, not by a remote URL.
            for needle in ["http://", "https://", "@import"] {
                assert!(!text.contains(needle), "{needle}");
            }
            assert!(text.contains("href=\"/favicon.svg\""));
            assert!(STYLE.contains("url(\"/assets/v1/geist.woff2\")"));
            // The policy forbids inline handlers and style attributes; the
            // script must not depend on either, or on evaluating text.
            for needle in [
                "innerHTML",
                "outerHTML",
                "insertAdjacentHTML",
                "document.write",
                "eval(",
                "new Function",
                " style=",
                "onclick=",
            ] {
                assert!(!text.contains(needle), "{needle}");
            }
        }
        for needle in [
            "http://",
            "https://",
            "@import",
            "unsafe-inline",
            "unsafe-eval",
        ] {
            assert!(!dashboard.contains(needle), "{needle}");
        }
        assert!(dashboard.contains("href=\"/favicon.svg\""));
        for asset in CONSOLE_ASSETS {
            let body = std::str::from_utf8(asset.bytes).unwrap_or("");
            assert!(!body.contains("eval("), "{}", asset.path);
            assert!(!body.contains("new Function"), "{}", asset.path);
        }
    }

    #[test]
    fn the_dashboard_page_stays_small() {
        // Setup and status are still one document, so every source byte is
        // sent. The dashboard is judged by gzip transfer size. About 200 kB
        // gzip is the initial target; 300 kB gzip is the architecture-review
        // threshold, not a reason to drop validation or accessibility work.
        let status = CORE.len() + STATUS_SCRIPT.len() + STYLE.len();
        let dashboard_raw: usize = CONSOLE_ASSETS.iter().map(|asset| asset.bytes.len()).sum();
        let dashboard_gzip: usize = CONSOLE_ASSETS
            .iter()
            .map(|asset| gzip_len(asset.bytes))
            .sum();
        let setup = CORE.len() + SETUP_SCRIPT.len() + STYLE.len();
        assert!(status < 72_000, "status page {status}");
        assert!(
            dashboard_gzip < 300_000,
            "dashboard gzip {dashboard_gzip} from {dashboard_raw} raw"
        );
        assert!(setup < 115_000, "setup page {setup}");
    }

    fn gzip_len(bytes: &[u8]) -> usize {
        use std::io::Write;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(bytes).expect("gzip console asset");
        encoder.finish().expect("gzip console asset").len()
    }

    #[test]
    fn the_setup_poll_follows_settled_push_uncertainty_onto_monitoring() {
        // Native delivery records a settled push trigger as `unobservable`.
        // The page has to show the server's accepted word and leave Test alert.
        let script = SETUP_SCRIPT;
        let refresh = script
            .split("async function refreshDelivery()")
            .nth(1)
            .unwrap()
            .split("function armPoll()")
            .next()
            .unwrap();
        assert!(refresh.contains("const next = furthest(box.status);"));
        assert!(refresh.contains("box.step === \"test\" && rank(next) > rank(box.step)"));
        let lines = script
            .split("function deliveryLines()")
            .nth(1)
            .unwrap()
            .split("function stopPoll()")
            .next()
            .unwrap();
        assert!(lines.contains("shownPhase(test.relay)"));
        assert!(lines.contains("shownPhase(test.push)"));
        let words = script
            .split("function phaseWord(")
            .nth(1)
            .unwrap()
            .split("function shownPhase(")
            .next()
            .unwrap();
        assert!(words.contains("push_unobservable"));
        assert!(words.contains("overall === \"relay_accepted\""));
    }

    #[test]
    fn each_page_names_its_view_and_only_the_status_page_may_be_indexed() {
        let dashboard = page(&settings(&[]), Page::Dashboard);
        assert!(html(&dashboard).contains("<body data-view=\"operator\">"));
        assert!(html(&dashboard).contains("<meta name=\"robots\" content=\"noindex\">"));
        assert!(html(&dashboard).contains("<title>Watchdog</title>"));
        assert!(html(&dashboard).contains("href=\"/favicon.ico\""));

        let status = page(&settings(&[("PUBLIC_STATUS_PAGE", "true")]), Page::Status);
        assert!(html(&status).contains("<body data-view=\"public\">"));
        assert!(!html(&status).contains("noindex"));
        assert!(html(&status).contains("<title>Service status</title>"));
    }

    #[test]
    fn the_status_title_is_escaped_and_a_bad_one_falls_back() {
        let titled = settings(&[
            ("PUBLIC_STATUS_PAGE", "true"),
            ("PUBLIC_STATUS_TITLE", "  Tom & Jerry's <b>status</b>  "),
        ]);
        assert!(html(&page(&titled, Page::Status))
            .contains("<title>Tom &amp; Jerry&#39;s &lt;b&gt;status&lt;/b&gt;</title>"));

        for bad in ["", "   ", "line\nbreak", &"x".repeat(81)] {
            let fallback = settings(&[("PUBLIC_STATUS_TITLE", bad)]);
            assert_eq!(fallback.public_status_title, "Service status", "{bad:?}");
        }
        assert_eq!(
            settings(&[("PUBLIC_STATUS_TITLE", &"x".repeat(80))])
                .public_status_title
                .len(),
            80
        );
    }

    #[test]
    fn the_cache_reuses_a_good_answer_for_thirty_seconds_only() {
        let cache = PublicStatusCache::new();
        assert!(cache.fresh(1_000).is_none());

        cache.store(
            1_000,
            &json_response(503, json!({"error": "status_unavailable"})),
        );
        assert!(cache.fresh(1_000).is_none());

        cache.store(1_000, &json_response(200, json!({"status": "operational"})));
        assert_eq!(cache.fresh(1_000).unwrap().body["status"], "operational");
        assert!(cache.fresh(1_000 + PUBLIC_STATUS_TTL_MS - 1).is_some());
        assert!(cache.fresh(1_000 + PUBLIC_STATUS_TTL_MS).is_none());
        // A clock that stepped back does not make an answer from the future fresh.
        assert!(cache.fresh(999).is_none());

        // A later failure does not displace the stored answer.
        cache.store(
            2_000,
            &json_response(503, json!({"error": "status_unavailable"})),
        );
        assert!(cache.fresh(2_000).is_some());
    }

    #[test]
    fn runtime_assets_are_allowlisted_and_typed() {
        let font = asset("/assets/v1/geist.woff2").unwrap();
        assert_eq!(font.status, 200);
        assert_eq!(font.content_type, "font/woff2");
        assert_eq!(font.body_bytes, GEIST);
        assert!(font
            .headers
            .iter()
            .any(|(name, value)| *name == "cache-control" && value.contains("immutable")));

        let logo = asset("/assets/v1/lockup-dark.svg").unwrap();
        assert_eq!(logo.content_type, "image/svg+xml");
        assert!(std::str::from_utf8(&logo.body_bytes)
            .unwrap()
            .contains("Watchdog by NostrMash"));

        assert!(asset("/assets/v1/../../brand/BRANDING.md").is_none());
        assert!(asset("/assets/console/../../brand/BRANDING.md").is_none());
        assert!(asset("/brand/svg/watchdog-lockup-dark.svg").is_none());
        let script = asset(CONSOLE_SCRIPT).unwrap();
        assert_eq!(script.content_type, "text/javascript; charset=utf-8");
        assert!(!script.body_bytes.is_empty());
        let style = asset(CONSOLE_STYLE).unwrap();
        assert_eq!(style.content_type, "text/css; charset=utf-8");
        assert_eq!(
            asset_for(&settings(&[]), "/favicon.ico").content_type,
            "image/x-icon"
        );
        let hidden = settings(&[
            ("DASHBOARD_ENABLED", "false"),
            ("PUBLIC_STATUS_PAGE", "false"),
        ]);
        assert_eq!(asset_for(&hidden, "/favicon.ico").status, 404);
    }
}
