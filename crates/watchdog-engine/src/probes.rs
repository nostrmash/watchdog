use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use watchdog_core::chain::{judge_electrum, judge_lightning, parse_electrum_target};
use watchdog_core::classify::{
    classify_alby, classify_btcpay, parse_alarms, parse_alby_info, parse_node_ready,
    parse_server_info, parse_synchronized,
};
use watchdog_core::clock::system_unix_ms;
use watchdog_core::domain::{
    check_result, misconfigured, network_failure, unknown_result, BlossomSpec, ChainCheckSpec,
    CheckResult, EsploraSpec, HttpCheckSpec, MonitorDefinition, MonitorStatus, NetCheckSpec,
    NostrRelaySpec,
};
use watchdog_core::heartbeat::{evaluate_heartbeat, HeartbeatRow};
use watchdog_core::http_judge::{judge_http, HttpObservation};
use watchdog_core::protocol::{judge_esplora_tip, judge_relay_session, nip11_auth_required};
use watchdog_core::redact::safe_version;
use watchdog_core::url_policy::{assert_probe_url, workers_websocket_url, UrlPolicy};
use watchdog_store::HeartbeatStored;

use crate::net_probes::{run_dns, run_tcp, run_tls};

/// The error a runtime returns for a kind of probe it cannot make.
pub const UNSUPPORTED: &str = "probe_unsupported";

/// The outbound network a probe may use. Every runtime sends HTTP requests.
/// A runtime that can also open sockets overrides `connect`, and one that
/// can read a server certificate overrides `certificate_expiry`.
pub trait HttpClient {
    fn send(
        &self,
        request: ProbeRequest,
    ) -> impl std::future::Future<Output = Result<ProbeResponse, String>>;

    /// Opens one TCP connection and closes it.
    fn connect(
        &self,
        request: ConnectRequest,
    ) -> impl std::future::Future<Output = Result<(), String>> {
        let _ = request;
        async { Err(UNSUPPORTED.to_string()) }
    }

    /// Completes a verified TLS handshake and returns when the server's
    /// certificate expires, as a Unix time in seconds. A certificate that
    /// fails validation is an error that starts with `certificate_`.
    fn certificate_expiry(
        &self,
        request: ConnectRequest,
    ) -> impl std::future::Future<Output = Result<i64, String>> {
        let _ = request;
        async { Err(UNSUPPORTED.to_string()) }
    }

    /// Speaks the public Primal cache socket. A runtime that cannot open it
    /// returns [`UNSUPPORTED`].
    fn primal_cache(
        &self,
        url: &str,
        note_id: &str,
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<(), String>> {
        let _ = (url, note_id, timeout);
        async { Err(UNSUPPORTED.to_string()) }
    }

    /// Opens one relay socket, sends one read-only REQ, and reads until EOSE.
    /// The implementation must not sign an AUTH challenge or publish an event.
    /// A runtime that cannot open the socket returns [`UNSUPPORTED`].
    fn relay_subscribe(
        &self,
        url: &str,
        timeout: Duration,
        allow_private: bool,
    ) -> impl std::future::Future<Output = Result<RelaySubscription, String>> {
        let _ = (url, timeout, allow_private);
        async { Err(UNSUPPORTED.to_string()) }
    }

    /// Publishes one event and fetches that same event. Sends at most one
    /// `EVENT` and one `REQ`. A runtime that cannot do this returns [`UNSUPPORTED`].
    fn relay_publish(
        &self,
        url: &str,
        event_json: &str,
        signer: &str,
        timeout: Duration,
        allow_private: bool,
    ) -> impl std::future::Future<Output = Result<RelayPublication, String>> {
        let _ = (url, event_json, signer, timeout, allow_private);
        async { Err(UNSUPPORTED.to_string()) }
    }

    /// Sends one Electrum `server.version` request and returns the reply line.
    /// The implementation must not send any other method. A runtime that
    /// cannot open the socket returns [`UNSUPPORTED`].
    fn electrum_server_version(
        &self,
        host: &str,
        port: u16,
        tls: bool,
        timeout: Duration,
        allow_private: bool,
    ) -> impl std::future::Future<Output = Result<String, String>> {
        let _ = (host, port, tls, timeout, allow_private);
        async { Err(UNSUPPORTED.to_string()) }
    }
}

/// What a read-only relay subscription observed. `latency_ms` is the time from
/// the REQ to the last frame the check read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelaySubscription {
    pub progress: watchdog_core::protocol::RelayProgress,
    pub latency_ms: i64,
}

/// One publish and the event the relay returned for it, if it returned one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayPublication {
    pub accepted: bool,
    pub fetched: Option<String>,
}

/// One connection to open, after the destination rules passed.
#[derive(Clone, Debug)]
pub struct ConnectRequest {
    /// A DNS name or an IP literal.
    pub host: String,
    pub port: u16,
    pub timeout: Duration,
    /// Whether a private address is an acceptable destination.
    pub allow_private: bool,
}

#[derive(Clone, Debug)]
pub struct ProbeRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: HashMap<String, String>,
    /// Present for `PUT`. Empty for a read.
    pub body: Vec<u8>,
    pub timeout: Duration,
    pub max_bytes: usize,
    /// Configured monitors may use the private-network profile. Discovered
    /// relays never set this.
    pub allow_private: bool,
}

#[derive(Clone, Debug)]
pub struct ProbeResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub too_large: bool,
}

#[derive(Clone, Copy)]
struct ReadinessTiming {
    timeout_ms: i64,
    deadline_ms: Option<i64>,
}

#[derive(Clone, Copy)]
pub(crate) struct ProbeBudget {
    pub default_timeout_ms: i64,
    pub cycle_remaining_ms: i64,
}

/// What one probe needs besides its monitor: limits from settings, the time
/// left in the cycle, and the stored heartbeat for a heartbeat monitor.
#[derive(Clone, Copy)]
pub(crate) struct ProbeContext<'a> {
    pub private_network: bool,
    pub budget: ProbeBudget,
    pub now: i64,
    pub stale_seconds: i64,
    pub progress_seconds: i64,
    pub heartbeat: Option<&'a HeartbeatStored>,
    /// The DNS-over-HTTPS resolver for `dns` checks.
    pub dns_resolver: &'a str,
    /// False on the Worker, which cannot pin a DNS answer. A hosted operator
    /// URL that is still a name is not fetched there. A trusted operator URL
    /// is fetched, and the residual rebinding risk remains.
    pub pins_dns: bool,
    /// A dedicated customer instance. Redirects are not followed, and a
    /// private-network profile is refused.
    pub hosted: bool,
}

/// Where an Alby Hub is and how to authenticate to it.
#[derive(Clone, Copy)]
struct AlbyHub<'a> {
    base_url: &'a str,
    routing_profile: &'a str,
    hub_name: &'a str,
    hub_region: &'a str,
    token: &'a str,
}

fn binding_suffix(id: &str) -> String {
    id.chars()
        .map(|character| {
            if character == '-' {
                '_'
            } else {
                character.to_ascii_uppercase()
            }
        })
        .collect()
}

fn monitor_secret(id: &str, get: &impl Fn(&str) -> String, fallback: &str) -> String {
    let owned = get(&format!("OPERATOR_SECRET_{}", binding_suffix(id)));
    if owned.is_empty() {
        get(fallback)
    } else {
        owned
    }
}

fn monitor_setting(
    id: &str,
    get: &impl Fn(&str) -> String,
    prefix: &str,
    fallback: &str,
) -> String {
    let owned = get(&format!("{prefix}{}", binding_suffix(id)));
    if owned.is_empty() {
        get(fallback)
    } else {
        owned
    }
}

/// Runs one probe and returns the result. The caller does not record a check.
pub async fn try_probe<H: HttpClient>(
    monitor: &MonitorDefinition,
    get: &impl Fn(&str) -> String,
    settings: &watchdog_core::settings::Settings,
    http: &H,
    now: i64,
) -> CheckResult {
    probe_monitor(
        monitor,
        get,
        &ProbeContext {
            private_network: settings.private_network,
            budget: ProbeBudget {
                default_timeout_ms: settings.timeout_ms,
                cycle_remaining_ms: settings.timeout_ms,
            },
            now,
            stale_seconds: settings.stale_seconds,
            progress_seconds: settings.progress_seconds,
            heartbeat: None,
            dns_resolver: &settings.dns_resolver,
            pins_dns: settings.pins_dns,
            hosted: settings.hosted,
        },
        http,
    )
    .await
}

pub(crate) async fn probe_monitor<H: HttpClient>(
    monitor: &MonitorDefinition,
    get: &impl Fn(&str) -> String,
    context: &ProbeContext<'_>,
    http: &H,
) -> CheckResult {
    let ProbeContext {
        private_network,
        budget,
        now,
        stale_seconds,
        progress_seconds,
        heartbeat,
        dns_resolver,
        pins_dns,
        hosted,
    } = *context;
    let timeout_ms = budget.default_timeout_ms;
    if hosted && !watchdog_core::hosted::kind_allowed(monitor.kind.as_str()) {
        return misconfigured("This check kind is outside the hosted limit.", None);
    }
    match monitor.kind {
        watchdog_core::CheckKind::Tcp
        | watchdog_core::CheckKind::Dns
        | watchdog_core::CheckKind::TlsExpiry => match &monitor.net {
            Some(NetCheckSpec::Tcp(spec)) => {
                run_tcp(spec, &get(&spec.address_var), private_network, budget, http).await
            }
            Some(NetCheckSpec::Dns(spec)) => {
                run_dns(
                    spec,
                    &get(&spec.name_var),
                    dns_resolver,
                    private_network,
                    timeout_ms,
                    http,
                )
                .await
            }
            Some(NetCheckSpec::TlsExpiry(spec)) => {
                run_tls(
                    spec,
                    &get(&spec.address_var),
                    private_network,
                    budget,
                    now,
                    http,
                )
                .await
            }
            None => unknown_result("This monitor kind is not implemented.", "schema", None),
        },
        watchdog_core::CheckKind::HttpJson | watchdog_core::CheckKind::Http => {
            let Some(spec) = &monitor.http else {
                return unknown_result("This monitor kind is not implemented.", "schema", None);
            };
            if let Some(secret) = spec.bearer_secret.as_deref() {
                if hosted {
                    let grants =
                        watchdog_core::trust::issued_grants(&get("HOSTED_ISSUED_CREDENTIALS"));
                    let allowed = grants.and_then(|grants| {
                        grants
                            .iter()
                            .find(|grant| grant.id == secret)
                            .ok_or("credential was not issued")
                            .and_then(|grant| {
                                grant.allows(
                                    watchdog_core::hosted::CredentialPurpose::Probe,
                                    &monitor.project_id,
                                    Some(spec.url_var.as_ref()),
                                )
                            })
                    });
                    if let Err(error) = allowed {
                        return misconfigured(error, None);
                    }
                }
                if get(secret).is_empty() {
                    return misconfigured("The health probe token is not configured.", None);
                }
            }
            run_http(
                spec,
                &get(&spec.url_var),
                private_network,
                pins_dns,
                budget,
                &get,
                http,
                hosted,
            )
            .await
        }
        watchdog_core::CheckKind::SignedHeartbeat => evaluate_heartbeat(
            heartbeat
                .map(|row| HeartbeatRow {
                    received_at: row.received_at,
                    progress_token: row.progress_token.clone(),
                    progress_changed_at: row.progress_changed_at,
                    idle: row.idle,
                    loop_at: row.loop_at,
                })
                .as_ref(),
            now,
            stale_seconds,
            progress_seconds,
        ),
        watchdog_core::CheckKind::AlbyHub => {
            let owned = monitor
                .http
                .as_ref()
                .map(|spec| get(&spec.url_var))
                .filter(|value| !value.is_empty());
            let fallback = get("ALBY_BASE_URL");
            let base_url = owned.as_deref().unwrap_or(fallback.as_str());
            let token = monitor_secret(&monitor.id, get, "ALBY_AUTH_TOKEN");
            let routing = monitor_setting(
                &monitor.id,
                get,
                "OPERATOR_PROFILE_",
                "ALBY_ROUTING_PROFILE",
            );
            let hub_name = monitor_setting(&monitor.id, get, "OPERATOR_HUB_", "ALBY_HUB_NAME");
            let hub_region =
                monitor_setting(&monitor.id, get, "OPERATOR_REGION_", "ALBY_HUB_REGION");
            run_alby(
                &AlbyHub {
                    base_url,
                    routing_profile: &routing,
                    hub_name: &hub_name,
                    hub_region: &hub_region,
                    token: &token,
                },
                private_network,
                timeout_ms,
                http,
            )
            .await
        }
        watchdog_core::CheckKind::Btcpay => {
            let owned = monitor
                .http
                .as_ref()
                .map(|spec| get(&spec.url_var))
                .filter(|value| !value.is_empty());
            let fallback = get("BTCPAY_BASE_URL");
            let api_key = monitor_secret(&monitor.id, get, "BTCPAY_API_KEY");
            run_btcpay(
                owned.as_deref().unwrap_or(fallback.as_str()),
                &api_key,
                private_network,
                timeout_ms,
                http,
            )
            .await
        }
        watchdog_core::CheckKind::PrimalWs => {
            crate::primal::probe_primal(get, private_network, budget, http).await
        }
        watchdog_core::CheckKind::NostrRelay => {
            let Some(spec) = &monitor.nostr else {
                return unknown_result("This monitor kind is not implemented.", "schema", None);
            };
            let identity = if spec.identity_var.is_empty() {
                String::new()
            } else {
                get(&spec.identity_var)
            };
            run_nostr_relay(
                spec,
                &get(&spec.url_var),
                &identity,
                now,
                private_network,
                timeout_ms,
                http,
            )
            .await
        }
        watchdog_core::CheckKind::Blossom => {
            let Some(spec) = &monitor.blossom else {
                return unknown_result("This monitor kind is not implemented.", "schema", None);
            };
            if spec.upload {
                let identity = if spec.identity_var.is_empty() {
                    String::new()
                } else {
                    get(&spec.identity_var)
                };
                run_blossom_upload(
                    spec,
                    &get(&spec.url_var),
                    &identity,
                    now,
                    private_network,
                    timeout_ms,
                    http,
                )
                .await
            } else {
                let digest = if spec.sha256_var.is_empty() {
                    String::new()
                } else {
                    get(&spec.sha256_var)
                };
                run_blossom(
                    spec,
                    &get(&spec.url_var),
                    &digest,
                    private_network,
                    timeout_ms,
                    http,
                )
                .await
            }
        }
        watchdog_core::CheckKind::Lightning => {
            let Some(ChainCheckSpec::Lightning(spec)) = &monitor.chain else {
                return unknown_result("This monitor kind is not implemented.", "schema", None);
            };
            let macaroon = if spec.macaroon_var.is_empty() {
                String::new()
            } else {
                get(&spec.macaroon_var)
            };
            run_lightning(
                &get(&spec.url_var),
                &macaroon,
                private_network,
                timeout_ms,
                http,
            )
            .await
        }
        watchdog_core::CheckKind::Electrum => {
            let Some(ChainCheckSpec::Electrum(spec)) = &monitor.chain else {
                return unknown_result("This monitor kind is not implemented.", "schema", None);
            };
            run_electrum(&get(&spec.address_var), private_network, timeout_ms, http).await
        }
        watchdog_core::CheckKind::Esplora => {
            let Some(spec) = &monitor.esplora else {
                return unknown_result("This monitor kind is not implemented.", "schema", None);
            };
            run_esplora(
                spec,
                &get(&spec.url_var),
                now,
                private_network,
                timeout_ms,
                http,
            )
            .await
        }
    }
}

/// Reads the Esplora tip and the age of that one block.
/// The routes are fixed. An address or transaction path is refused before any request.
async fn run_esplora<H: HttpClient>(
    spec: &EsploraSpec,
    url: &str,
    now_ms: i64,
    private_network: bool,
    timeout_ms: i64,
    http: &H,
) -> CheckResult {
    let root = match esplora_root(url, private_network) {
        Ok(root) => root,
        Err(result) => return result,
    };
    let Ok(height_url) = root.join("blocks/tip/height") else {
        return misconfigured("The Esplora server URL failed the outbound policy.", None);
    };
    let started = system_unix_ms();
    let height = match esplora_get(http, height_url.as_str(), private_network, timeout_ms, 32).await
    {
        Ok(response) => response,
        Err(error) => return network_failure(&error, "", system_unix_ms().saturating_sub(started)),
    };
    let latency = system_unix_ms().saturating_sub(started);
    let Some(height_text) = esplora_text(&height) else {
        return esplora_transport(&height, latency);
    };
    if tip_number(&height_text).is_none() {
        return judge_esplora_tip(
            &height_text,
            "",
            b"{}",
            0,
            spec.max_tip_age_seconds,
            latency,
        );
    }
    let Ok(hash_url) = root.join("blocks/tip/hash") else {
        return misconfigured("The Esplora server URL failed the outbound policy.", None);
    };
    let hash = match esplora_get(http, hash_url.as_str(), private_network, timeout_ms, 80).await {
        Ok(response) => response,
        Err(error) => return network_failure(&error, "", latency),
    };
    let Some(hash_text) = esplora_text(&hash) else {
        return esplora_transport(&hash, latency);
    };
    let hash_id = hash_text.trim().to_ascii_lowercase();
    if !is_sha256(&hash_id) {
        return judge_esplora_tip(
            &height_text,
            &hash_id,
            b"{}",
            0,
            spec.max_tip_age_seconds,
            latency,
        );
    }
    let Ok(block_url) = root.join(&format!("block/{hash_id}")) else {
        return misconfigured("The Esplora server URL failed the outbound policy.", None);
    };
    let block = match esplora_get(
        http,
        block_url.as_str(),
        private_network,
        timeout_ms,
        65_536,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => return network_failure(&error, "", latency),
    };
    let Some(block_body) = esplora_bytes(&block) else {
        return esplora_transport(&block, latency);
    };
    judge_esplora_tip(
        &height_text,
        &hash_id,
        block_body,
        now_ms / 1000,
        spec.max_tip_age_seconds,
        latency,
    )
}

fn esplora_root(url: &str, private_network: bool) -> Result<url::Url, CheckResult> {
    if url.is_empty() {
        return Err(misconfigured("The Esplora server is not configured.", None));
    }
    let Ok(parsed) = probe_target(url, private_network) else {
        return Err(misconfigured(
            "The Esplora server URL failed the outbound policy.",
            None,
        ));
    };
    if parsed.scheme() != "https" {
        return Err(misconfigured("The Esplora server must use https.", None));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(misconfigured(
            "The Esplora server URL must not carry a query.",
            None,
        ));
    }
    for segment in parsed
        .path()
        .split('/')
        .filter(|segment| !segment.is_empty())
    {
        let lower = segment.to_ascii_lowercase();
        if matches!(lower.as_str(), "address" | "tx" | "txs" | "scripthash") || is_sha256(segment) {
            return Err(misconfigured(
                "The Esplora check reads the tip. It does not look up an address or a transaction.",
                None,
            ));
        }
    }
    let mut root = parsed;
    let path = root.path().trim_end_matches('/');
    root.set_path(&format!("{path}/"));
    Ok(root)
}

fn tip_number(body: &str) -> Option<&str> {
    let height = body.trim();
    if height.is_empty() || height.len() > 10 || !height.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    height.parse::<u64>().ok().filter(|value| *value > 0)?;
    Some(height)
}

fn esplora_text(response: &ProbeResponse) -> Option<String> {
    if response.status != 200 || response.too_large {
        return None;
    }
    Some(String::from_utf8_lossy(&response.body).into_owned())
}

fn esplora_bytes(response: &ProbeResponse) -> Option<&[u8]> {
    if response.status != 200 || response.too_large {
        return None;
    }
    Some(&response.body)
}

fn esplora_transport(response: &ProbeResponse, latency: i64) -> CheckResult {
    if response.too_large {
        return check_result(
            MonitorStatus::Down,
            Some("response_limit"),
            "The Esplora response is larger than the check allows.",
            Some(latency),
            None,
        );
    }
    check_result(
        MonitorStatus::Down,
        Some("http"),
        "The Esplora tip request did not succeed.",
        Some(latency),
        None,
    )
}

async fn esplora_get<H: HttpClient>(
    http: &H,
    url: &str,
    private_network: bool,
    timeout_ms: i64,
    max_bytes: usize,
) -> Result<ProbeResponse, String> {
    http.send(ProbeRequest {
        method: "GET",
        url: url.to_string(),
        headers: HashMap::new(),
        body: Vec::new(),
        timeout: Duration::from_millis(timeout_ms.max(1) as u64),
        max_bytes,
        allow_private: private_network,
    })
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_http<H: HttpClient>(
    spec: &HttpCheckSpec,
    url: &str,
    private_network: bool,
    pins_dns: bool,
    budget: ProbeBudget,
    get: &impl Fn(&str) -> String,
    http: &H,
    hosted: bool,
) -> CheckResult {
    if url.is_empty() {
        return misconfigured("The readiness URL is not configured.", None);
    }
    if hosted && private_network {
        return misconfigured("A hosted instance cannot probe a private network.", None);
    }
    if hosted && spec.max_bytes > watchdog_core::hosted::LIMITS.max_response_bytes {
        return misconfigured(
            "The response cap is larger than a hosted instance allows.",
            None,
        );
    }
    if url.contains("nsec1") {
        return misconfigured("The probe would send a credential.", None);
    }
    if hosted {
        if let Some(secret) = spec.bearer_secret.as_deref() {
            let allowed = watchdog_core::trust::issued_grants(&get("HOSTED_ISSUED_CREDENTIALS"))
                .and_then(|grants| {
                    grants
                        .iter()
                        .find(|grant| grant.id == secret)
                        .ok_or("credential was not issued")
                        .and_then(|grant| grant.destination_ok(Some(spec.url_var.as_ref())))
                });
            if let Err(error) = allowed {
                return misconfigured(error, None);
            }
        }
    }
    if hosted && !pins_dns {
        let named = url::Url::parse(url)
            .ok()
            .and_then(|parsed| parsed.host_str().map(str::to_string))
            .is_some_and(|host| watchdog_core::url_policy::operator_host_is_name(&host));
        if named {
            return misconfigured(
                "This runtime cannot pin DNS. A URL-string check does not prevent rebinding, so a hosted target cannot be a hostname here.",
                None,
            );
        }
    }
    let host = url::Url::parse(url).map(|item| item.host_str().unwrap_or("").to_string());
    let Ok(host) = host else {
        return misconfigured("The readiness URL failed the outbound policy.", None);
    };
    let Ok(target) = assert_probe_url(
        url,
        UrlPolicy {
            allow_hosts: &[host.as_str()],
            private_network,
        },
    ) else {
        return misconfigured("The readiness URL failed the outbound policy.", None);
    };
    if target.path() != spec.expected_path {
        return misconfigured(
            format!("The readiness URL must use {}.", spec.expected_path),
            None,
        );
    }
    let bearer = spec.bearer_secret.as_deref().map(get).unwrap_or_default();
    if spec.timeout_ms.is_none() && spec.liveness.is_none() {
        return fetch_checked(
            spec,
            target,
            private_network,
            ReadinessTiming {
                timeout_ms: budget.default_timeout_ms,
                deadline_ms: None,
            },
            &bearer,
            http,
            0,
            hosted,
        )
        .await;
    }
    run_budgeted(spec, target, private_network, budget, &bearer, http, hosted).await
}

/// The name summaries use for the service a check watches.
struct Subject<'a>(Option<&'a str>);

impl Subject<'_> {
    fn leading(&self) -> &str {
        self.0.unwrap_or("The service")
    }

    fn inline(&self) -> &str {
        self.0.unwrap_or("the service")
    }
}

fn duration_text(ms: i64) -> String {
    match ms {
        1_000 => "1 second".to_string(),
        ms if ms % 1_000 == 0 => format!("{} seconds", ms / 1_000),
        ms => format!("{ms} ms"),
    }
}

/// Readiness with its own timeout, bounded by what is left of the check
/// cycle, followed by the liveness fallback when readiness did not pass.
async fn run_budgeted<H: HttpClient>(
    spec: &HttpCheckSpec,
    target: url::Url,
    private_network: bool,
    budget: ProbeBudget,
    bearer: &str,
    http: &H,
    hosted: bool,
) -> CheckResult {
    let subject = Subject(spec.service.as_deref());
    let full_timeout_ms = spec.timeout_ms.unwrap_or(budget.default_timeout_ms);
    let liveness_reserve_ms = spec.liveness.as_ref().map_or(0, |item| item.timeout_ms);
    let available_ms = budget.cycle_remaining_ms;
    let timeout_ms = (available_ms - liveness_reserve_ms).min(full_timeout_ms);
    if timeout_ms <= 0 {
        return unknown_result(
            format!(
                "The check cycle ran out of time for {} readiness.",
                subject.inline()
            ),
            "budget",
            None,
        );
    }
    let started = system_unix_ms();
    let mut result = fetch_checked(
        spec,
        target.clone(),
        private_network,
        ReadinessTiming {
            timeout_ms,
            deadline_ms: Some(started + timeout_ms),
        },
        bearer,
        http,
        0,
        hosted,
    )
    .await;
    if matches!(
        result.status,
        MonitorStatus::Healthy | MonitorStatus::Misconfigured
    ) {
        return result;
    }
    let timed_out = result.error_class.as_deref() == Some("timeout");
    if timed_out && timeout_ms < full_timeout_ms {
        result = unknown_result(
            format!(
                "The check cycle ended before {}'s full readiness timeout.",
                subject.inline()
            ),
            "budget",
            result.latency_ms,
        );
    } else if timed_out {
        result.summary = format!(
            "{} readiness timed out after {}.",
            subject.leading(),
            duration_text(full_timeout_ms)
        );
    }
    let Some(liveness) = &spec.liveness else {
        return result;
    };
    let liveness_timeout_ms = (started + available_ms - system_unix_ms()).min(liveness.timeout_ms);
    if liveness_timeout_ms > 0 {
        let mut liveness_url = target;
        liveness_url.set_path(&liveness.path);
        liveness_url.set_query(None);
        liveness_url.set_fragment(None);
        let alive = http
            .send(ProbeRequest {
                method: "GET",
                url: liveness_url.to_string(),
                headers: HashMap::from([
                    ("accept".to_string(), "text/plain".to_string()),
                    ("cache-control".to_string(), "no-cache".to_string()),
                ]),
                body: Vec::new(),
                timeout: Duration::from_millis(liveness_timeout_ms as u64),
                max_bytes: watchdog_core::catalog::LIVENESS_MAX_BYTES,
                allow_private: private_network,
            })
            .await
            .is_ok_and(|response| {
                response.status == 200
                    && !response.too_large
                    && String::from_utf8_lossy(&response.body).trim() == liveness.expected_body
            });
        let liveness = if alive {
            format!("{} is responding.", subject.leading())
        } else {
            format!("{} liveness could not be confirmed.", subject.leading())
        };
        result.summary = format!("{} {liveness}", result.summary);
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn fetch_checked<H: HttpClient>(
    spec: &HttpCheckSpec,
    target: url::Url,
    private_network: bool,
    timing: ReadinessTiming,
    bearer: &str,
    http: &H,
    hop: u8,
    hosted: bool,
) -> CheckResult {
    let started = system_unix_ms();
    let remaining_ms = timing
        .deadline_ms
        .map_or(timing.timeout_ms, |deadline| deadline - started);
    if remaining_ms <= 0 {
        return network_failure("probe_timeout", "", timing.timeout_ms);
    }
    let mut headers = HashMap::from([
        ("accept".to_string(), "application/json".to_string()),
        ("cache-control".to_string(), "no-cache".to_string()),
    ]);
    if bearer.contains("nsec1") {
        return misconfigured("The probe would send a credential.", None);
    }
    if !bearer.is_empty() {
        headers.insert("authorization".to_string(), format!("Bearer {bearer}"));
    }
    let response = match http
        .send(ProbeRequest {
            method: "GET",
            url: target.to_string(),
            headers,
            body: Vec::new(),
            timeout: Duration::from_millis(remaining_ms as u64),
            max_bytes: spec.max_bytes,
            allow_private: private_network,
        })
        .await
    {
        Ok(response) => response,
        Err(error) => {
            return network_failure(
                &error,
                "",
                watchdog_core::clock::system_unix_ms().saturating_sub(started),
            )
        }
    };
    let latency = watchdog_core::clock::system_unix_ms().saturating_sub(started);
    // A redirect is followed unless the catalog expects that status itself.
    if (300..400).contains(&response.status) && !spec.expected_statuses.contains(&response.status) {
        if hosted {
            return misconfigured(
                "The readiness endpoint redirected. A hosted probe did not follow it.",
                Some(latency),
            );
        }
        if !bearer.is_empty() {
            return misconfigured(
                "The readiness endpoint redirected. The authenticated probe did not follow it.",
                Some(latency),
            );
        }
        if hop >= 2 {
            return misconfigured(
                "The readiness endpoint redirected too many times.",
                Some(latency),
            );
        }
        let Some(location) = response.headers.get("location") else {
            return misconfigured(
                "The readiness endpoint returned a redirect without a location.",
                Some(latency),
            );
        };
        let Ok(next) = target.join(location) else {
            return misconfigured(
                "The readiness endpoint redirected outside its allowlist.",
                Some(latency),
            );
        };
        let host = target.host_str().unwrap_or("");
        let Ok(next) = assert_probe_url(
            next.as_str(),
            UrlPolicy {
                allow_hosts: &[host],
                private_network,
            },
        ) else {
            return misconfigured(
                "The readiness endpoint redirected outside its allowlist.",
                Some(latency),
            );
        };
        return Box::pin(fetch_checked(
            spec,
            next,
            private_network,
            timing,
            bearer,
            http,
            hop + 1,
            hosted,
        ))
        .await;
    }
    if !spec.dependencies.is_empty() && response.status == 503 {
        return dependencies_unavailable(spec, &response, latency);
    }
    if response.too_large {
        return judge_http(
            spec,
            &HttpObservation {
                status: response.status,
                body: None,
                text: None,
                too_large: true,
                not_json: false,
                latency_ms: latency,
            },
        );
    }
    let text = String::from_utf8_lossy(&response.body);
    let (body, not_json) = if text.trim().is_empty() {
        (None, false)
    } else {
        match serde_json::from_str::<Value>(&text) {
            Ok(value) => (Some(value), false),
            Err(_) => (None, true),
        }
    };
    judge_http(
        spec,
        &HttpObservation {
            status: response.status,
            body,
            text: spec.body_contains.as_ref().map(|_| text.to_string()),
            too_large: false,
            not_json,
            latency_ms: latency,
        },
    )
}

/// Names the failing dependencies a 503 readiness body reports. Only the
/// labels the catalog lists can appear; the body's own text never does.
fn dependencies_unavailable(
    spec: &HttpCheckSpec,
    response: &ProbeResponse,
    latency: i64,
) -> CheckResult {
    let mut failures = Vec::new();
    if let Ok(body) = parse_body(response) {
        let checks = &body["checks"];
        for dependency in &spec.dependencies {
            let listed = body["failedChecks"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item.as_str() == Some(dependency.name.as_ref()))
            });
            let reported = &checks[dependency.name.as_ref()];
            if !listed
                && reported.as_bool() != Some(false)
                && reported.as_str() != Some("unavailable")
            {
                continue;
            }
            let error = checks[format!("{}Error", dependency.name)].as_str();
            failures.push(
                dependency
                    .errors
                    .iter()
                    .find(|(code, _)| error == Some(code.as_ref()))
                    .map_or(dependency.label.as_ref(), |(_, label)| label.as_ref()),
            );
        }
    }
    let subject_name = spec.service.as_deref();
    let subject_holder = Subject(subject_name);
    let subject = subject_holder.leading();
    let summary = if failures.is_empty() {
        format!("{subject} readiness returned HTTP 503.")
    } else {
        format!(
            "{subject} readiness returned HTTP 503 ({}).",
            failures.join(", ")
        )
    };
    check_result(
        MonitorStatus::Down,
        Some("http_status"),
        summary,
        Some(latency),
        None,
    )
}

async fn run_alby<H: HttpClient>(
    hub: &AlbyHub<'_>,
    private_network: bool,
    timeout_ms: i64,
    http: &H,
) -> CheckResult {
    let AlbyHub {
        base_url,
        routing_profile,
        hub_name,
        hub_region,
        token,
    } = *hub;
    if base_url.is_empty() {
        return misconfigured("The Alby Hub base URL is not configured.", None);
    }
    let Ok(parsed) = url::Url::parse(base_url) else {
        return misconfigured("The Alby Hub URL failed the outbound policy.", None);
    };
    let host = parsed.host_str().unwrap_or("").to_string();
    let Ok(target) = assert_probe_url(
        base_url,
        UrlPolicy {
            allow_hosts: &[host.as_str()],
            private_network,
        },
    ) else {
        return misconfigured("The Alby Hub URL failed the outbound policy.", None);
    };
    if host == "my.albyhub.com" && routing_profile != "alby_cloud" {
        return misconfigured(
            "The shared Alby Cloud origin requires routing profile alby_cloud.",
            None,
        );
    }
    if routing_profile == "alby_cloud" && hub_name.is_empty() {
        return misconfigured("Alby Cloud routing requires ALBY_HUB_NAME.", None);
    }
    if !routing_profile.is_empty()
        && routing_profile != "self_hosted"
        && routing_profile != "alby_cloud"
    {
        return misconfigured(
            "ALBY_ROUTING_PROFILE must be self_hosted or alby_cloud.",
            None,
        );
    }
    let mut headers = HashMap::from([("accept".to_string(), "application/json".to_string())]);
    if routing_profile == "alby_cloud" {
        headers.insert("AlbyHub-Name".to_string(), hub_name.to_string());
        if !hub_region.is_empty() {
            headers.insert("AlbyHub-Region".to_string(), hub_region.to_string());
        }
    }
    if !token.is_empty() {
        headers.insert("authorization".to_string(), format!("Bearer {token}"));
    }
    let info_url = target.join("/api/info").unwrap_or(target.clone());
    let started = watchdog_core::clock::system_unix_ms();
    let info = match vendor_get(
        http,
        info_url.as_str(),
        headers.clone(),
        timeout_ms,
        32_768,
        private_network,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            return hub_unreachable(
                &error,
                watchdog_core::clock::system_unix_ms().saturating_sub(started),
            )
        }
    };
    let latency = watchdog_core::clock::system_unix_ms().saturating_sub(started);
    if matches!(info.status, 401 | 403) {
        return misconfigured("The Alby Hub rejected the read-only token.", Some(latency));
    }
    let info_json = parse_body(&info);
    if info.too_large || info_json.is_err() || !(200..300).contains(&info.status) {
        if !(200..300).contains(&info.status) && info_json.is_ok() {
            return watchdog_core::check_result(
                MonitorStatus::Down,
                Some("http_status"),
                "The Alby Hub info endpoint failed.",
                Some(latency),
                None,
            );
        }
        return unknown_result(
            "The Alby Hub info response did not match the expected schema.",
            "schema",
            Some(latency),
        );
    }
    let info_value = info_json.unwrap_or(Value::Null);
    let Some(parsed_info) = parse_alby_info(&info_value) else {
        return unknown_result(
            "The Alby Hub info response did not match the expected schema.",
            "schema",
            Some(latency),
        );
    };
    let version = safe_version(Some(&parsed_info.version));
    if token.is_empty() {
        let mut result = misconfigured(
            "The Alby Hub read-only token is not configured, so node health was not checked.",
            Some(latency),
        );
        result.observed_version = version;
        return result;
    }
    let health_url = target.join("/api/health").unwrap_or(target.clone());
    let node_url = target.join("/api/node/status").unwrap_or(target.clone());
    let health = vendor_get(
        http,
        health_url.as_str(),
        headers.clone(),
        timeout_ms,
        16_384,
        private_network,
    )
    .await;
    let node = vendor_get(
        http,
        node_url.as_str(),
        headers,
        timeout_ms,
        16_384,
        private_network,
    )
    .await;
    let done = watchdog_core::clock::system_unix_ms().saturating_sub(started);
    let unauthorized = matches!(&health, Ok(response) if matches!(response.status, 401 | 403))
        || matches!(&node, Ok(response) if matches!(response.status, 401 | 403));
    if unauthorized {
        let mut result = misconfigured(
            "The Alby Hub read-only token was rejected or has expired.",
            Some(done),
        );
        result.error_class = Some("unauthorized".to_string());
        result.observed_version = version.clone();
        return result;
    }
    let node_unreachable = match &node {
        Err(_) => true,
        Ok(response) if matches!(response.status, 502..=504) => true,
        _ => false,
    };
    if node_unreachable {
        return check_result(
            MonitorStatus::Degraded,
            Some("node_unreachable"),
            "The Alby Hub is up and the Lightning node could not be reached.",
            Some(done),
            version.clone(),
        );
    }
    let Ok(health) = health else {
        return check_result(
            MonitorStatus::Degraded,
            Some("http_status"),
            "The Alby Hub is up and the health endpoint could not be reached.",
            Some(done),
            version,
        );
    };
    let Ok(node) = node else {
        return check_result(
            MonitorStatus::Degraded,
            Some("node_unreachable"),
            "The Alby Hub is up and the Lightning node could not be reached.",
            Some(done),
            version,
        );
    };
    let (Ok(health_body), Ok(node_body)) = (parse_body(&health), parse_body(&node)) else {
        return unknown_result(
            "The Alby Hub health response did not match the expected schema.",
            "schema",
            Some(done),
        );
    };
    if !(200..300).contains(&health.status) || !(200..300).contains(&node.status) {
        return watchdog_core::check_result(
            MonitorStatus::Degraded,
            Some("http_status"),
            "The Alby Hub API responded, but the health or node status endpoint failed.",
            Some(done),
            version,
        );
    }
    let Ok(alarms) = parse_alarms(&health_body) else {
        return unknown_result(
            "The Alby Hub health response did not match the expected schema.",
            "schema",
            Some(done),
        );
    };
    let Ok(node_ready) = parse_node_ready(&node_body) else {
        return unknown_result(
            "The Alby Hub node status response did not match the expected schema.",
            "schema",
            Some(done),
        );
    };
    classify_alby(&parsed_info, &alarms, node_ready, done)
}

async fn run_btcpay<H: HttpClient>(
    base_url: &str,
    api_key: &str,
    private_network: bool,
    timeout_ms: i64,
    http: &H,
) -> CheckResult {
    if base_url.is_empty() {
        return misconfigured("The BTCPay base URL is not configured.", None);
    }
    let Ok(parsed) = url::Url::parse(base_url) else {
        return misconfigured("The BTCPay URL failed the outbound policy.", None);
    };
    let host = parsed.host_str().unwrap_or("").to_string();
    let Ok(target) = assert_probe_url(
        base_url,
        UrlPolicy {
            allow_hosts: &[host.as_str()],
            private_network,
        },
    ) else {
        return misconfigured("The BTCPay URL failed the outbound policy.", None);
    };
    let started = watchdog_core::clock::system_unix_ms();
    let health_url = target.join("/api/v1/health").unwrap_or(target.clone());
    let health = match vendor_get(
        http,
        health_url.as_str(),
        json_headers(None),
        timeout_ms,
        16_384,
        private_network,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            return vendor_error(
                &error,
                watchdog_core::clock::system_unix_ms().saturating_sub(started),
            )
        }
    };
    let health_latency = watchdog_core::clock::system_unix_ms().saturating_sub(started);
    if matches!(health.status, 401 | 403) {
        return misconfigured(
            "The BTCPay health endpoint rejected the request.",
            Some(health_latency),
        );
    }
    let Ok(health_body) = parse_body(&health) else {
        return unknown_result(
            "The BTCPay health response did not match the expected schema.",
            "schema",
            Some(health_latency),
        );
    };
    if !(200..300).contains(&health.status) {
        return watchdog_core::check_result(
            MonitorStatus::Down,
            Some("http_status"),
            "The BTCPay health endpoint failed.",
            Some(health_latency),
            None,
        );
    }
    let Ok(synchronized) = parse_synchronized(&health_body) else {
        return unknown_result(
            "The BTCPay health response did not match the expected schema.",
            "schema",
            Some(health_latency),
        );
    };
    if api_key.is_empty() {
        return watchdog_core::check_result(
            MonitorStatus::Degraded,
            Some(if synchronized {
                "coverage_incomplete"
            } else {
                "unsynchronized"
            }),
            if synchronized {
                "BTCPay public health passed. Version, sync detail, and payment-processor status were not checked because no read-only key is configured."
            } else {
                "BTCPay public health says the server is not synchronized. Server info was not checked because no read-only key is configured."
            },
            Some(health_latency),
            None,
        );
    }
    let info_url = target.join("/api/v1/server/info").unwrap_or(target);
    let mut headers = json_headers(None);
    headers.insert("authorization".to_string(), format!("token {api_key}"));
    let info = match vendor_get(
        http,
        info_url.as_str(),
        headers,
        timeout_ms,
        32_768,
        private_network,
    )
    .await
    {
        Ok(response) => response,
        Err(error) => {
            return vendor_error(
                &error,
                watchdog_core::clock::system_unix_ms().saturating_sub(started),
            )
        }
    };
    let latency = watchdog_core::clock::system_unix_ms().saturating_sub(started);
    if matches!(info.status, 401 | 403) {
        return watchdog_core::check_result(
            MonitorStatus::Misconfigured,
            Some("unauthorized"),
            if synchronized {
                "BTCPay is up, but the server info key was rejected or lacks access."
            } else {
                "BTCPay is up but not synchronized, and the server info key was rejected."
            },
            Some(latency),
            None,
        );
    }
    let Ok(info_body) = parse_body(&info) else {
        return unknown_result(
            "The BTCPay server info response did not match the expected schema.",
            "schema",
            Some(latency),
        );
    };
    if !(200..300).contains(&info.status) {
        return unknown_result(
            "The BTCPay server info response did not match the expected schema.",
            "schema",
            Some(latency),
        );
    }
    let Some(info) = parse_server_info(&info_body) else {
        return unknown_result(
            "The BTCPay server info response did not match the expected schema.",
            "schema",
            Some(latency),
        );
    };
    classify_btcpay(synchronized, &info, latency)
}

fn json_headers(extra: Option<(&str, String)>) -> HashMap<String, String> {
    let mut headers = HashMap::from([("accept".to_string(), "application/json".to_string())]);
    if let Some((key, value)) = extra {
        headers.insert(key.to_string(), value);
    }
    headers
}

async fn vendor_get<H: HttpClient>(
    http: &H,
    url: &str,
    headers: HashMap<String, String>,
    timeout_ms: i64,
    max_bytes: usize,
    allow_private: bool,
) -> Result<ProbeResponse, String> {
    let response = http
        .send(ProbeRequest {
            method: "GET",
            url: url.to_string(),
            headers,
            body: Vec::new(),
            timeout: Duration::from_millis(timeout_ms as u64),
            max_bytes,
            allow_private,
        })
        .await?;
    if (300..400).contains(&response.status) {
        return Err("vendor redirect refused".to_string());
    }
    Ok(response)
}

async fn run_nostr_relay<H: HttpClient>(
    spec: &NostrRelaySpec,
    url: &str,
    identity: &str,
    now_ms: i64,
    private_network: bool,
    timeout_ms: i64,
    http: &H,
) -> CheckResult {
    let info = match relay_info_url(url) {
        Ok(info) => info,
        Err("empty") => return misconfigured("The relay URL is not configured.", None),
        Err(_) => return misconfigured("The relay URL must use wss or https.", None),
    };
    let socket_url = info.replacen("https://", "wss://", 1);
    if workers_websocket_url(&socket_url).is_err() {
        return misconfigured("The relay URL must use wss on the public TLS port.", None);
    }
    let Ok(target) = probe_target(&info, private_network) else {
        return misconfigured("The relay URL failed the outbound policy.", None);
    };
    let started = system_unix_ms();
    let response = http
        .send(ProbeRequest {
            method: "GET",
            url: target.to_string(),
            headers: HashMap::from([("accept".into(), "application/nostr+json".into())]),
            body: Vec::new(),
            timeout: Duration::from_millis(timeout_ms.max(1) as u64),
            max_bytes: 65_536,
            allow_private: private_network,
        })
        .await;
    let latency = system_unix_ms().saturating_sub(started);
    let response = match response {
        Ok(response) => response,
        Err(error) => return network_failure(&error, "", latency),
    };
    if response.too_large {
        return check_result(
            MonitorStatus::Down,
            Some("response_limit"),
            "The relay information document is larger than the check allows.",
            Some(latency),
            None,
        );
    }
    if response.status != 200 {
        return check_result(
            MonitorStatus::Down,
            Some("http"),
            "The relay information request did not succeed.",
            Some(latency),
            None,
        );
    }
    let document = watchdog_core::protocol::judge_nip11(
        &response.body,
        &spec.require_nips,
        latency,
        spec.max_latency_ms,
    );
    if !matches!(
        document.status,
        MonitorStatus::Healthy | MonitorStatus::Degraded
    ) {
        return document;
    }
    let session = http
        .relay_subscribe(
            &socket_url,
            Duration::from_millis(timeout_ms.max(1) as u64),
            private_network,
        )
        .await;
    let session = match session {
        Ok(session) => session,
        Err(error) if error == UNSUPPORTED => {
            return unknown_result(
                "This runtime cannot open a relay socket.",
                "unsupported",
                Some(latency),
            );
        }
        Err(error) if error == "relay_response_too_large" => {
            return check_result(
                MonitorStatus::Down,
                Some("response_limit"),
                "The relay subscription is larger than the check allows.",
                Some(latency),
                None,
            );
        }
        Err(error) => return network_failure(&error, "", latency),
    };
    let readonly = judge_relay_session(
        document.status == MonitorStatus::Degraded,
        &session.progress,
        nip11_auth_required(&response.body),
        spec.expect_auth,
        session.latency_ms,
        spec.max_latency_ms,
    );
    if !spec.active
        || !matches!(
            readonly.status,
            MonitorStatus::Healthy | MonitorStatus::Degraded
        )
    {
        return readonly;
    }
    if identity.is_empty() {
        return misconfigured("The relay test identity is not configured.", Some(latency));
    }
    let created_at = (now_ms / 1000).max(0) as u64;
    let probe = match watchdog_notify::relay_probe_event(identity, created_at) {
        Ok(probe) => probe,
        Err(_) => {
            return misconfigured("The relay test identity is not configured.", Some(latency));
        }
    };
    let published = match http
        .relay_publish(
            &socket_url,
            &probe.json,
            identity,
            Duration::from_millis(timeout_ms.max(1) as u64),
            private_network,
        )
        .await
    {
        Ok(published) => published,
        Err(error) if error == UNSUPPORTED => {
            return unknown_result(
                "This runtime cannot publish a relay event.",
                "unsupported",
                Some(latency),
            );
        }
        Err(error) => return network_failure(&error, "", latency),
    };
    let mut published = watchdog_core::protocol::judge_relay_publication(
        published.accepted,
        published.fetched.as_deref(),
        &probe.id,
        &probe.pubkey,
        &probe.content,
        latency,
    );
    if readonly.status == MonitorStatus::Degraded && published.status == MonitorStatus::Healthy {
        published.status = MonitorStatus::Degraded;
        published.error_class = readonly.error_class;
        published.summary = format!(
            "The relay stored the test event and returned it. {}",
            readonly.summary
        );
    }
    published
}

async fn run_blossom<H: HttpClient>(
    spec: &BlossomSpec,
    url: &str,
    expected_sha256: &str,
    private_network: bool,
    timeout_ms: i64,
    http: &H,
) -> CheckResult {
    if url.is_empty() {
        return misconfigured("The blob URL is not configured.", None);
    }
    if !is_sha256(expected_sha256) {
        return misconfigured("The expected blob SHA-256 is not configured.", None);
    }
    let Ok(target) = probe_target(url, private_network) else {
        return misconfigured("The blob URL failed the outbound policy.", None);
    };
    let started = system_unix_ms();
    let response = http
        .send(ProbeRequest {
            method: "GET",
            url: target.to_string(),
            headers: HashMap::new(),
            body: Vec::new(),
            timeout: Duration::from_millis(timeout_ms.max(1) as u64),
            max_bytes: spec.max_bytes,
            allow_private: private_network,
        })
        .await;
    let latency = system_unix_ms().saturating_sub(started);
    let response = match response {
        Ok(response) => response,
        Err(error) => return network_failure(&error, "", latency),
    };
    watchdog_core::protocol::judge_blossom(
        response.status,
        &response.body,
        response.too_large,
        expected_sha256,
        latency,
    )
}

/// Uploads unique bytes to a fixture, fetches them back, and deletes only
/// when the upload response says this test identity owns that one object.
async fn run_blossom_upload<H: HttpClient>(
    spec: &BlossomSpec,
    url: &str,
    identity: &str,
    now_ms: i64,
    private_network: bool,
    timeout_ms: i64,
    http: &H,
) -> CheckResult {
    if url.is_empty() {
        return misconfigured("The Blossom server is not configured.", None);
    }
    if identity.is_empty() {
        return misconfigured("The Blossom test identity is not configured.", None);
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return misconfigured("The Blossom server URL failed the outbound policy.", None);
    };
    if parsed.scheme() != "https" {
        return misconfigured("The Blossom fixture server must use https.", None);
    }
    let Some(host) = parsed.host_str() else {
        return misconfigured("The Blossom server URL failed the outbound policy.", None);
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if matches!(
        host.as_str(),
        "blossom-api.smartflow.social" | "blossom.smartflow.social"
    ) {
        return misconfigured(
            "An active Blossom upload is not sent to the SmartFlowSocial server.",
            None,
        );
    }
    let Ok(mut origin) = probe_target(url, private_network) else {
        return misconfigured("The Blossom server URL failed the outbound policy.", None);
    };
    // A path is not an identity and is not where the blob is stored.
    origin.set_path("");
    origin.set_query(None);
    origin.set_fragment(None);
    let bytes = match unique_blossom_bytes(now_ms) {
        Ok(bytes) => bytes,
        Err(_) => {
            return misconfigured("The Blossom test bytes could not be generated.", None);
        }
    };
    if bytes.len() > spec.max_bytes {
        return misconfigured("The blob is larger than the check allows.", None);
    }
    let digest = watchdog_core::protocol::blossom_digest(&bytes);
    let created_at = (now_ms / 1000).max(0) as u64;
    let created_at = created_at.saturating_sub(if created_at > 0 { 1 } else { 0 });
    let auth = match watchdog_notify::blossom_authorization(
        identity, "upload", &digest, &host, created_at,
    ) {
        Ok(auth) => auth,
        Err(_) => return misconfigured("The Blossom test identity is not configured.", None),
    };
    let started = system_unix_ms();
    let exchange = BlossomExchange {
        http,
        timeout_ms,
        max_bytes: spec.max_bytes,
        private_network,
        started,
    };
    let upload_url = origin_join(&origin, "upload");
    let uploaded = match exchange
        .send(
            "PUT",
            &upload_url,
            blossom_headers(&auth.header, Some(&digest), bytes.len()),
            bytes.clone(),
        )
        .await
    {
        Ok(response) => response,
        Err(result) => return result,
    };
    let judgement = watchdog_core::protocol::judge_blossom_upload(
        uploaded.status,
        &uploaded.body,
        &digest,
        bytes.len(),
        &auth.pubkey,
    );
    if !judgement.allows_delete() {
        return upload_stopped(judgement, uploaded.status, latency_since(started));
    }
    let fetched = match exchange
        .send(
            "GET",
            &origin_join(&origin, &digest),
            HashMap::new(),
            Vec::new(),
        )
        .await
    {
        Ok(response) => response,
        Err(result) => return result,
    };
    let compared = watchdog_core::protocol::judge_blossom(
        fetched.status,
        &fetched.body,
        fetched.too_large,
        &digest,
        latency_since(started),
    );
    if compared.status != MonitorStatus::Healthy {
        let mut result = compared;
        result.summary = format!("{} Delete was skipped.", result.summary);
        return result;
    }
    let delete_auth = match watchdog_notify::blossom_authorization(
        identity, "delete", &digest, &host, created_at,
    ) {
        Ok(auth) => auth,
        Err(_) => return misconfigured("The Blossom test identity is not configured.", None),
    };
    let deleted = match exchange
        .send(
            "DELETE",
            &origin_join(&origin, &digest),
            blossom_headers(&delete_auth.header, None, 0),
            Vec::new(),
        )
        .await
    {
        Ok(response) => response,
        Err(result) => return result,
    };
    if !watchdog_core::protocol::blossom_delete_succeeded(deleted.status) {
        return check_result(
            MonitorStatus::Down,
            Some("http"),
            "The delete was not accepted.",
            Some(latency_since(started)),
            None,
        );
    }
    check_result(
        MonitorStatus::Healthy,
        None,
        "The blob SHA-256 matches. The unique upload was deleted.",
        Some(latency_since(started)),
        None,
    )
}

fn upload_stopped(
    judgement: watchdog_core::protocol::BlossomUpload,
    status: u16,
    latency_ms: i64,
) -> CheckResult {
    use watchdog_core::protocol::BlossomUpload;
    let (state, class) = match judgement {
        BlossomUpload::Refused if status == 401 => (MonitorStatus::Down, Some("auth")),
        BlossomUpload::Refused => (MonitorStatus::Down, Some("policy")),
        BlossomUpload::Shared => (MonitorStatus::Degraded, Some("shared")),
        BlossomUpload::Unclear => (MonitorStatus::Degraded, Some("ownership")),
        BlossomUpload::NotThisBlob => (MonitorStatus::Down, Some("protocol")),
        BlossomUpload::Unique => (MonitorStatus::Down, Some("protocol")),
    };
    check_result(state, class, judgement.summary(), Some(latency_ms), None)
}

fn unique_blossom_bytes(now_ms: i64) -> Result<Vec<u8>, &'static str> {
    let (entropy, _) = watchdog_notify::generate_operational_token()?;
    let mut bytes = format!("watchdog-blossom-{now_ms}-").into_bytes();
    bytes.extend_from_slice(&entropy);
    Ok(bytes)
}

fn blossom_headers(
    authorization: &str,
    digest: Option<&str>,
    len: usize,
) -> HashMap<String, String> {
    let mut headers = HashMap::from([("authorization".to_string(), authorization.to_string())]);
    if let Some(digest) = digest {
        headers.insert(
            "content-type".to_string(),
            "application/octet-stream".to_string(),
        );
        headers.insert("content-length".to_string(), len.to_string());
        headers.insert("x-sha-256".to_string(), digest.to_string());
    }
    headers
}

fn origin_join(origin: &url::Url, path: &str) -> String {
    let mut url = origin.clone();
    url.set_path(path);
    url.set_query(None);
    url.set_fragment(None);
    url.to_string()
}

fn latency_since(started: i64) -> i64 {
    system_unix_ms().saturating_sub(started)
}

struct BlossomExchange<'a, H: HttpClient> {
    http: &'a H,
    timeout_ms: i64,
    max_bytes: usize,
    private_network: bool,
    started: i64,
}

impl<H: HttpClient> BlossomExchange<'_, H> {
    async fn send(
        &self,
        method: &'static str,
        url: &str,
        headers: HashMap<String, String>,
        body: Vec<u8>,
    ) -> Result<ProbeResponse, CheckResult> {
        let remaining = self
            .timeout_ms
            .saturating_sub(latency_since(self.started))
            .max(1);
        match self
            .http
            .send(ProbeRequest {
                method,
                url: url.to_string(),
                headers,
                body,
                timeout: Duration::from_millis(remaining as u64),
                max_bytes: self.max_bytes,
                allow_private: self.private_network,
            })
            .await
        {
            Ok(response) => Ok(response),
            Err(error) => Err(network_failure(&error, "", latency_since(self.started))),
        }
    }
}

/// `wss` becomes the HTTPS URL of the NIP-11 document. `ws` and `http` are rejected.
fn relay_info_url(raw: &str) -> Result<String, &'static str> {
    let url = raw.trim();
    if url.is_empty() {
        return Err("empty");
    }
    if let Some(rest) = url.strip_prefix("wss://") {
        return Ok(format!("https://{rest}"));
    }
    if url.starts_with("https://") {
        return Ok(url.to_string());
    }
    Err("scheme")
}

fn hub_unreachable(error: &str, latency_ms: i64) -> CheckResult {
    let message = error.to_ascii_lowercase();
    let summary = if message.contains("timeout") || message.contains("aborted") {
        "The Alby Hub could not be reached before the timeout."
    } else if message.contains("cert") || message.contains("tls") || message.contains("ssl") {
        "The Alby Hub failed TLS validation."
    } else if message.contains("dns")
        || message.contains("enotfound")
        || message.contains("getaddrinfo")
    {
        "The Alby Hub host could not be resolved."
    } else {
        "The Alby Hub could not be reached."
    };
    check_result(
        MonitorStatus::Down,
        Some("hub_unreachable"),
        summary,
        Some(latency_ms),
        None,
    )
}

fn read_only_macaroon(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 4_096
        && value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b' ')
        && !value.to_ascii_lowercase().starts_with("lnbc")
        && !value.to_ascii_lowercase().starts_with("lntb")
}

async fn run_lightning<H: HttpClient>(
    url: &str,
    macaroon: &str,
    private_network: bool,
    timeout_ms: i64,
    http: &H,
) -> CheckResult {
    if url.is_empty() {
        return misconfigured("The Lightning node URL is not configured.", None);
    }
    if !macaroon.is_empty() && !read_only_macaroon(macaroon) {
        return misconfigured(
            "The Lightning credential is not a read-only macaroon.",
            None,
        );
    }
    let Ok(mut target) = probe_target(url, private_network) else {
        return misconfigured("The Lightning node URL failed the outbound policy.", None);
    };
    if target.path().split('/').any(|part| {
        let part = part.to_ascii_lowercase();
        matches!(
            part.as_str(),
            "invoice" | "invoices" | "payment" | "payments" | "pay"
        )
    }) {
        return misconfigured("A Lightning check only reads getinfo.", None);
    }
    let path = target.path().trim_end_matches('/').to_string();
    let next = if path.is_empty() || path == "/" {
        "/v1/getinfo".to_string()
    } else if path.ends_with("/v1/getinfo") {
        path
    } else {
        format!("{path}/v1/getinfo")
    };
    target.set_path(&next);
    target.set_query(None);
    target.set_fragment(None);
    let mut headers = HashMap::from([("accept".to_string(), "application/json".to_string())]);
    if !macaroon.is_empty() {
        headers.insert("grpc-metadata-macaroon".to_string(), macaroon.to_string());
    }
    let started = system_unix_ms();
    let response = http
        .send(ProbeRequest {
            method: "GET",
            url: target.to_string(),
            headers,
            body: Vec::new(),
            timeout: Duration::from_millis(timeout_ms.max(1) as u64),
            max_bytes: 65_536,
            allow_private: private_network,
        })
        .await;
    let latency = system_unix_ms().saturating_sub(started);
    let response = match response {
        Ok(response) => response,
        Err(error) => return network_failure(&error, "", latency),
    };
    let mut result = judge_lightning(
        response.status,
        std::str::from_utf8(&response.body).unwrap_or(""),
    );
    result.latency_ms = Some(latency);
    result
}

async fn run_electrum<H: HttpClient>(
    address: &str,
    private_network: bool,
    timeout_ms: i64,
    http: &H,
) -> CheckResult {
    if address.is_empty() {
        return misconfigured("The Electrum address is not configured.", None);
    }
    let Ok(target) = parse_electrum_target(address, private_network) else {
        return misconfigured("The Electrum address failed the outbound policy.", None);
    };
    let started = system_unix_ms();
    let reply = http
        .electrum_server_version(
            &target.host,
            target.port,
            target.tls,
            Duration::from_millis(timeout_ms.max(1) as u64),
            private_network,
        )
        .await;
    let latency = system_unix_ms().saturating_sub(started);
    match reply {
        Ok(line) => {
            let mut result = judge_electrum(&line);
            result.latency_ms = Some(latency);
            result
        }
        Err(error) if error == UNSUPPORTED => unknown_result(
            "This runtime cannot run an Electrum check.",
            "probe_unsupported",
            Some(latency),
        ),
        Err(error) => network_failure(&error, "", latency),
    }
}

fn probe_target(url: &str, private_network: bool) -> Result<url::Url, ()> {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|item| item.host_str().map(str::to_string))
        .ok_or(())?;
    assert_probe_url(
        url,
        UrlPolicy {
            allow_hosts: &[host.as_str()],
            private_network,
        },
    )
    .map_err(|_| ())
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_body(response: &ProbeResponse) -> Result<Value, ()> {
    if response.too_large || response.body.is_empty() {
        return Err(());
    }
    serde_json::from_slice(&response.body).map_err(|_| ())
}

fn vendor_error(error: &str, latency_ms: i64) -> CheckResult {
    if error.contains("redirect") {
        misconfigured(
            "The vendor endpoint redirected. The probe did not follow it.",
            Some(latency_ms),
        )
    } else {
        network_failure(error, "", latency_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use watchdog_core::catalog::monitor_by_id;
    use watchdog_core::protocol::RelayProgress;
    use watchdog_core::{ElectrumSpec, LightningSpec};

    struct ScriptedHttp {
        responses: RefCell<VecDeque<Result<ProbeResponse, String>>>,
        requests: RefCell<Vec<ProbeRequest>>,
        subscription: RefCell<Result<RelaySubscription, String>>,
        subscribed: Cell<bool>,
        publication: RefCell<Option<RelayPublication>>,
        published: Cell<u32>,
        electrum: RefCell<Result<String, String>>,
        electrum_calls: Cell<u32>,
    }

    impl HttpClient for ScriptedHttp {
        async fn send(&self, request: ProbeRequest) -> Result<ProbeResponse, String> {
            self.requests.borrow_mut().push(request);
            self.responses
                .borrow_mut()
                .pop_front()
                .expect("unexpected HTTP request")
        }

        async fn relay_subscribe(
            &self,
            url: &str,
            timeout: Duration,
            allow_private: bool,
        ) -> Result<RelaySubscription, String> {
            let _ = (url, timeout, allow_private);
            self.subscribed.set(true);
            self.subscription.borrow().clone()
        }

        async fn relay_publish(
            &self,
            url: &str,
            event_json: &str,
            signer: &str,
            timeout: Duration,
            allow_private: bool,
        ) -> Result<RelayPublication, String> {
            let _ = (url, signer, timeout, allow_private);
            self.published.set(self.published.get() + 1);
            let Some(publication) = self.publication.borrow().clone() else {
                return Err("unexpected publish".into());
            };
            if publication.accepted && publication.fetched.is_none() {
                return Ok(RelayPublication {
                    accepted: true,
                    fetched: Some(event_json.to_string()),
                });
            }
            Ok(publication)
        }

        async fn electrum_server_version(
            &self,
            host: &str,
            port: u16,
            tls: bool,
            timeout: Duration,
            allow_private: bool,
        ) -> Result<String, String> {
            let _ = (host, port, tls, timeout, allow_private);
            self.electrum_calls
                .set(self.electrum_calls.get().saturating_add(1));
            self.electrum.borrow().clone()
        }
    }

    fn answered() -> Result<RelaySubscription, String> {
        Ok(RelaySubscription {
            progress: RelayProgress {
                eose: true,
                auth_challenged: false,
                malformed: false,
            },
            latency_ms: 15,
        })
    }

    fn response(status: u16, body: &str) -> Result<ProbeResponse, String> {
        Ok(ProbeResponse {
            status,
            headers: HashMap::new(),
            body: body.as_bytes().to_vec(),
            too_large: false,
        })
    }

    fn scripted(
        responses: impl IntoIterator<Item = Result<ProbeResponse, String>>,
    ) -> ScriptedHttp {
        scripted_session(responses, answered())
    }

    fn scripted_session(
        responses: impl IntoIterator<Item = Result<ProbeResponse, String>>,
        subscription: Result<RelaySubscription, String>,
    ) -> ScriptedHttp {
        ScriptedHttp {
            responses: RefCell::new(responses.into_iter().collect()),
            requests: RefCell::default(),
            subscription: RefCell::new(subscription),
            subscribed: Cell::new(false),
            publication: RefCell::new(None),
            published: Cell::new(0),
            electrum: RefCell::new(Err(UNSUPPORTED.to_string())),
            electrum_calls: Cell::new(0),
        }
    }

    #[tokio::test]
    async fn alby_distinguishes_node_health_alarms_credentials_and_schema_drift() {
        let info = r#"{"version":"1.2.3","running":true,"unlocked":true}"#;
        for (alarms, node, status, error) in [
            (
                r#"{"alarms":[]}"#,
                r#"{"isReady":true,"internalNodeStatus":"private detail"}"#,
                MonitorStatus::Healthy,
                None,
            ),
            (
                "{}",
                r#"{"isReady":false}"#,
                MonitorStatus::Degraded,
                Some("node_not_ready"),
            ),
            (
                r#"{"alarms":[{"kind":"channels_offline"}]}"#,
                r#"{"isReady":true}"#,
                MonitorStatus::Degraded,
                Some("channels_offline"),
            ),
            (
                r#"{"alarms":["channels_offline"]}"#,
                r#"{"node_ready":true}"#,
                MonitorStatus::Degraded,
                Some("channels_offline"),
            ),
            (
                r#"{"alarms":[{"kind":"unrecognized"}]}"#,
                r#"{"isReady":true}"#,
                MonitorStatus::Unknown,
                Some("schema"),
            ),
            (
                r#"{"alarms":[{}]}"#,
                r#"{"isReady":true}"#,
                MonitorStatus::Unknown,
                Some("schema"),
            ),
        ] {
            let http = scripted([
                response(200, info),
                response(200, alarms),
                response(200, node),
            ]);
            let check = run_alby(
                &AlbyHub {
                    base_url: "https://hub.example",
                    routing_profile: "self_hosted",
                    hub_name: "",
                    hub_region: "",
                    token: "fixture",
                },
                false,
                1000,
                &http,
            )
            .await;
            assert_eq!(
                (check.status, check.error_class.as_deref()),
                (status, error)
            );
            assert!(!check.summary.contains("private detail"));
            assert!(http.responses.borrow().is_empty());
        }
        let http = scripted([response(200, info)]);
        let no_key = run_alby(
            &AlbyHub {
                base_url: "https://hub.example",
                routing_profile: "self_hosted",
                hub_name: "",
                hub_region: "",
                token: "",
            },
            false,
            1000,
            &http,
        )
        .await;
        assert_eq!(no_key.status, MonitorStatus::Misconfigured);
        assert_eq!(no_key.observed_version.as_deref(), Some("1.2.3"));
        let http = scripted([
            response(200, info),
            response(401, "{}"),
            response(401, "{}"),
        ]);
        let expired = run_alby(
            &AlbyHub {
                base_url: "https://hub.example",
                routing_profile: "self_hosted",
                hub_name: "",
                hub_region: "",
                token: "fixture",
            },
            false,
            1000,
            &http,
        )
        .await;
        assert_eq!(expired.error_class.as_deref(), Some("unauthorized"));
    }

    #[tokio::test]
    async fn alby_names_the_chain_source_without_its_address() {
        let secret = "ssl://secret.example:50002";
        let cases = [
            (
                format!(
                    r#"{{"version":"1.2.3","running":true,"unlocked":true,"backendType":"LDK","chainDataSourceType":"esplora","chainDataSourceAddress":"{secret}"}}"#
                ),
                MonitorStatus::Healthy,
                None,
                Some("Esplora"),
            ),
            (
                r#"{"version":"1.2.3","running":true,"unlocked":true,"backendType":"LDK","chainDataSourceType":"electrum"}"#
                    .into(),
                MonitorStatus::Healthy,
                None,
                Some("Electrum"),
            ),
            (
                r#"{"version":"1.2.3","running":true,"unlocked":true,"backendType":"LDK"}"#.into(),
                MonitorStatus::Degraded,
                Some("chain_source"),
                None,
            ),
            (
                r#"{"version":"1.2.3","running":true,"unlocked":true,"backendType":"CASHU","chainDataSourceType":"esplora"}"#
                    .into(),
                MonitorStatus::Degraded,
                Some("lightning_backend"),
                None,
            ),
            (
                r#"{"version":"1.2.3","running":true,"unlocked":true,"backendType":"wallet"}"#
                    .into(),
                MonitorStatus::Unknown,
                Some("schema"),
                None,
            ),
        ];
        for (info, status, error, source) in cases {
            let http = scripted([
                response(200, &info),
                response(200, r#"{"alarms":[]}"#),
                response(200, r#"{"isReady":true}"#),
            ]);
            let check = run_alby(
                &AlbyHub {
                    base_url: "https://hub.example",
                    routing_profile: "self_hosted",
                    hub_name: "",
                    hub_region: "",
                    token: "fixture",
                },
                false,
                1000,
                &http,
            )
            .await;
            assert_eq!(
                (check.status, check.error_class.as_deref()),
                (status, error)
            );
            if let Some(source) = source {
                assert!(check.summary.contains(source));
            }
            assert!(!check.summary.contains(secret));
            assert!(!check.summary.contains("secret.example"));
        }
    }

    #[tokio::test]
    async fn btcpay_distinguishes_lightning_from_the_on_chain_processor() {
        let health = r#"{"synchronized":true}"#;
        for (info, error) in [
            (
                r#"{"version":"2.4.2","fullySynched":true,"syncStatus":[{"paymentMethodId":"BTC-LN","available":false}]}"#,
                Some("lightning_unavailable"),
            ),
            (
                r#"{"version":"2.4.2","fullySynched":true,"syncStatus":[{"paymentMethodId":"BTC-CHAIN","available":false}]}"#,
                Some("chain_unavailable"),
            ),
            (
                r#"{"version":"2.4.2","fullySynched":true,"syncStatus":[{"paymentMethodId":"BTC-LN","available":false},{"paymentMethodId":"BTC-CHAIN","available":false}]}"#,
                Some("processor_unavailable"),
            ),
            (
                r#"{"version":"2.4.2","fullySynched":true,"syncStatus":[{"paymentMethodId":"BTC-LN","available":true},{"paymentMethodId":"BTC-CHAIN","available":true}]}"#,
                None,
            ),
        ] {
            let http = scripted([response(200, health), response(200, info)]);
            let check = run_btcpay("https://pay.example", "fixture", false, 1000, &http).await;
            assert_eq!(check.error_class.as_deref(), error);
            assert!(!check.summary.contains("BTC-"));
            assert_eq!(http.requests.borrow()[1].method, "GET");
        }
    }

    #[tokio::test]
    async fn btcpay_requires_processor_coverage_for_a_healthy_result() {
        let health = r#"{"synchronized":true}"#;
        let http = scripted([response(200, health)]);
        let no_key = run_btcpay("https://pay.example", "", false, 1000, &http).await;
        assert_eq!(no_key.error_class.as_deref(), Some("coverage_incomplete"));
        for (code, info, status, error) in [
            (
                200,
                r#"{"version":"2.4.2","fullySynched":true}"#,
                MonitorStatus::Healthy,
                None,
            ),
            (
                200,
                r#"{"version":"2.4.2","fullySynched":false}"#,
                MonitorStatus::Degraded,
                Some("unsynchronized"),
            ),
            (
                200,
                r#"{"version":"2.4.2","syncStatus":[{"available":false}]}"#,
                MonitorStatus::Degraded,
                Some("processor_unavailable"),
            ),
            (
                200,
                r#"{"version":"2.4.2","fullySynched":"yes"}"#,
                MonitorStatus::Unknown,
                Some("schema"),
            ),
            (
                403,
                "{}",
                MonitorStatus::Misconfigured,
                Some("unauthorized"),
            ),
        ] {
            let http = scripted([response(200, health), response(code, info)]);
            let check = run_btcpay("https://pay.example", "fixture", false, 1000, &http).await;
            assert_eq!(
                (check.status, check.error_class.as_deref()),
                (status, error)
            );
            let requests = http.requests.borrow();
            assert!(!requests[0].headers.contains_key("authorization"));
            assert_eq!(requests[1].headers["authorization"], "token fixture");
        }
    }

    #[tokio::test]
    async fn alby_separates_an_unreachable_hub_from_an_unreachable_node() {
        let info = r#"{"version":"1.2.3","running":true,"unlocked":true}"#;
        let http = scripted([Err("probe_connect_failed".into())]);
        let hub = run_alby(
            &AlbyHub {
                base_url: "https://hub.example",
                routing_profile: "self_hosted",
                hub_name: "",
                hub_region: "",
                token: "fixture",
            },
            false,
            1000,
            &http,
        )
        .await;
        assert_eq!(hub.status, MonitorStatus::Down);
        assert_eq!(hub.error_class.as_deref(), Some("hub_unreachable"));
        assert_eq!(http.requests.borrow().len(), 1);
        assert_eq!(http.requests.borrow()[0].method, "GET");
        assert!(http.requests.borrow()[0].url.ends_with("/api/info"));

        let http = scripted([
            response(200, info),
            response(200, r#"{"alarms":[]}"#),
            Err("probe_connect_failed".into()),
        ]);
        let node = run_alby(
            &AlbyHub {
                base_url: "https://hub.example",
                routing_profile: "self_hosted",
                hub_name: "",
                hub_region: "",
                token: "fixture",
            },
            false,
            1000,
            &http,
        )
        .await;
        assert_eq!(node.status, MonitorStatus::Degraded);
        assert_eq!(node.error_class.as_deref(), Some("node_unreachable"));
        assert_eq!(node.observed_version.as_deref(), Some("1.2.3"));
        assert_eq!(http.requests.borrow().len(), 3);
        assert!(http.requests.borrow()[2].url.ends_with("/api/node/status"));
        assert!(http
            .requests
            .borrow()
            .iter()
            .all(|request| request.method == "GET"));

        let http = scripted([
            response(200, info),
            response(200, r#"{"alarms":[]}"#),
            response(503, "gateway"),
        ]);
        let gateway = run_alby(
            &AlbyHub {
                base_url: "https://hub.example",
                routing_profile: "self_hosted",
                hub_name: "",
                hub_region: "",
                token: "fixture",
            },
            false,
            1000,
            &http,
        )
        .await;
        assert_eq!(gateway.error_class.as_deref(), Some("node_unreachable"));
        assert_ne!(gateway.status, MonitorStatus::Down);

        let http = scripted([
            response(200, info),
            Err("probe_connect_failed".into()),
            response(200, r#"{"isReady":true}"#),
        ]);
        let health = run_alby(
            &AlbyHub {
                base_url: "https://hub.example",
                routing_profile: "self_hosted",
                hub_name: "",
                hub_region: "",
                token: "fixture",
            },
            false,
            1000,
            &http,
        )
        .await;
        assert_eq!(health.status, MonitorStatus::Degraded);
        assert_eq!(health.error_class.as_deref(), Some("http_status"));
    }

    #[tokio::test]
    async fn btcpay_reports_a_measured_sync_gap_without_calling_it_healthy() {
        let health = r#"{"synchronized":true}"#;
        let behind = r#"{"version":"2.4.2","fullySynched":true,"syncStatus":[{"paymentMethodId":"BTC-CHAIN","available":true,"chainHeight":100,"syncHeight":90}]}"#;
        let http = scripted([response(200, health), response(200, behind)]);
        let lag = run_btcpay("https://pay.example", "fixture", false, 1000, &http).await;
        assert_eq!(lag.status, MonitorStatus::Degraded);
        assert_eq!(lag.error_class.as_deref(), Some("sync_lag"));
        assert!(lag.summary.contains("10"));
        assert!(!lag.summary.contains("BTC-"));
        assert!(!http.requests.borrow()[0]
            .headers
            .contains_key("authorization"));
        assert!(http
            .requests
            .borrow()
            .iter()
            .all(|request| request.method == "GET" && request.body.is_empty()));

        let unsynced = r#"{"version":"2.4.2","fullySynched":false,"syncStatus":[{"paymentMethodId":"BTC-LN","available":true,"nodeInformation":{"headers":80,"blocks":80}}]}"#;
        let http = scripted([response(200, health), response(200, unsynced)]);
        let flag = run_btcpay("https://pay.example", "fixture", false, 1000, &http).await;
        assert_eq!(flag.error_class.as_deref(), Some("unsynchronized"));

        let caught_up = r#"{"version":"2.4.2","fullySynched":true,"syncStatus":[{"available":true,"chainHeight":100,"syncHeight":100}]}"#;
        let http = scripted([response(200, health), response(200, caught_up)]);
        let current = run_btcpay("https://pay.example", "fixture", false, 1000, &http).await;
        assert_eq!(current.status, MonitorStatus::Healthy);
    }

    #[tokio::test]
    async fn read_only_chain_checks_do_not_pay_or_broadcast() {
        let pubkey = "02aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let macaroon = "readonly-fixture";
        let http = scripted([response(
            200,
            &format!(r#"{{"identity_pubkey":"{pubkey}","synced_to_chain":true,"alias":"hidden"}}"#),
        )]);
        let monitor = chain_monitor(
            watchdog_core::CheckKind::Lightning,
            ChainCheckSpec::Lightning(LightningSpec {
                url_var: "LN_URL".into(),
                macaroon_var: "LN_MACAROON".into(),
            }),
        );
        let get = |key: &str| match key {
            "LN_URL" => "https://lightning.example".into(),
            "LN_MACAROON" => macaroon.into(),
            _ => String::new(),
        };
        let result = probe_monitor(&monitor, &get, &protocol_context(), &http).await;
        assert_eq!(result.status, MonitorStatus::Healthy);
        assert!(!result.summary.contains(macaroon));
        assert!(!result.summary.contains("hidden"));
        {
            let requests = http.requests.borrow();
            let request = &requests[0];
            assert_eq!(request.method, "GET");
            assert!(request.body.is_empty());
            assert!(request.url.ends_with("/v1/getinfo"));
            assert_eq!(request.headers["grpc-metadata-macaroon"], macaroon);
        }

        let http = scripted([response(
            200,
            &format!(r#"{{"identity_pubkey":"{pubkey}","synced_to_chain":false}}"#),
        )]);
        let behind = probe_monitor(&monitor, &get, &protocol_context(), &http).await;
        assert_eq!(behind.error_class.as_deref(), Some("sync_lag"));

        let http = scripted([]);
        *http.electrum.borrow_mut() =
            Ok(r#"{"jsonrpc":"2.0","result":["ElectrumX 1.16.0","1.4"],"id":1}"#.into());
        let monitor = chain_monitor(
            watchdog_core::CheckKind::Electrum,
            ChainCheckSpec::Electrum(ElectrumSpec {
                address_var: "ELECTRUM_ADDRESS".into(),
            }),
        );
        let get = |key: &str| match key {
            "ELECTRUM_ADDRESS" => "ssl://electrum.example:50002".into(),
            _ => String::new(),
        };
        let version = probe_monitor(&monitor, &get, &protocol_context(), &http).await;
        assert_eq!(version.status, MonitorStatus::Healthy);
        assert!(http.requests.borrow().is_empty());
        assert_eq!(http.electrum_calls.get(), 1);
    }

    #[tokio::test]
    async fn authenticated_gateway_probes_stop_at_a_redirect() {
        let monitor = monitor_by_id("nostrmash-read-gateway-deep").unwrap();
        let http = scripted([Ok(ProbeResponse {
            status: 302,
            headers: HashMap::from([(
                "location".into(),
                "https://other.example/health/deep".into(),
            )]),
            body: Vec::new(),
            too_large: false,
        })]);
        let check = run_http(
            &monitor.http.unwrap(),
            "https://gateway.example/health/deep",
            false,
            true,
            ProbeBudget {
                default_timeout_ms: 1000,
                cycle_remaining_ms: 5000,
            },
            &|_| "fixture".into(),
            &http,
            false,
        )
        .await;
        assert_eq!(check.status, MonitorStatus::Misconfigured);
        let requests = http.requests.borrow();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].headers["authorization"], "Bearer fixture");
    }

    #[tokio::test]
    async fn a_hosted_probe_does_not_follow_a_redirect() {
        let mut spec = plain_spec();
        spec.bearer_secret = None;
        spec.expected_statuses = vec![200];
        let http = scripted([Ok(ProbeResponse {
            status: 302,
            headers: HashMap::from([("location".into(), "https://orders.example/other".into())]),
            body: Vec::new(),
            too_large: false,
        })]);
        let check = run_http(
            &spec,
            "https://orders.example/ready",
            false,
            true,
            ProbeBudget {
                default_timeout_ms: 1_000,
                cycle_remaining_ms: 5_000,
            },
            &|_| String::new(),
            &http,
            true,
        )
        .await;
        assert_eq!(check.status, MonitorStatus::Misconfigured);
        assert!(check.summary.contains("hosted probe"));
        assert_eq!(http.requests.borrow().len(), 1);
    }

    #[tokio::test]
    async fn a_probe_token_is_not_sent_to_an_unrelated_target() {
        let mut spec = plain_spec();
        spec.bearer_secret = Some("cred-probe-orders".into());
        spec.expected_path = "/ready".into();
        spec.expected_statuses = vec![200];
        let budget = ProbeBudget {
            default_timeout_ms: 1_000,
            cycle_remaining_ms: 5_000,
        };
        let issued = "cred-probe-orders=probe@orders>cred-target-orders";
        let get = |key: &str| match key {
            "HOSTED_ISSUED_CREDENTIALS" => issued.to_string(),
            "cred-probe-orders" => "secret-token".to_string(),
            _ => String::new(),
        };
        spec.url_var = "cred-target-other".into();
        let http = scripted([Ok(ProbeResponse {
            status: 200,
            headers: HashMap::new(),
            body: Vec::new(),
            too_large: false,
        })]);
        let refused = run_http(
            &spec,
            "https://1.1.1.1/ready",
            false,
            true,
            budget,
            &get,
            &http,
            true,
        )
        .await;
        assert_eq!(refused.status, MonitorStatus::Misconfigured);
        assert!(refused.summary.contains("credential_destination_mismatch"));
        assert!(http.requests.borrow().is_empty());

        spec.url_var = "cred-target-orders".into();
        let http = scripted([Ok(ProbeResponse {
            status: 200,
            headers: HashMap::new(),
            body: Vec::new(),
            too_large: false,
        })]);
        let allowed = run_http(
            &spec,
            "https://1.1.1.1/ready",
            false,
            true,
            budget,
            &get,
            &http,
            true,
        )
        .await;
        assert!(
            !allowed.summary.contains("credential_destination"),
            "{}",
            allowed.summary
        );
        let requests = http.requests.borrow();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].headers["authorization"], "Bearer secret-token");
    }

    #[tokio::test]
    async fn a_loaded_hosted_policy_reaches_probe_dispatch() {
        let present = |key: &str| match key {
            "HOSTED_INSTANCE" => Some("true".to_string()),
            "CHECK_CONCURRENCY" => Some("6".to_string()),
            "PRIVATE_NETWORK_PROFILE" => Some("true".to_string()),
            "WATCHDOG_REVISION" => Some("0123456789abcdef0123456789abcdef01234567".to_string()),
            "WATCHDOG_RUNTIME" => Some("native".to_string()),
            "ORDERS_URL" => Some("https://example.com/ready".to_string()),
            _ => None,
        };
        let mut vars = watchdog_core::trust::retain_process_bindings(present);
        assert!(!vars.contains_key("ORDERS_URL"));
        watchdog_core::trust::stamp_runtime(&mut vars, watchdog_core::catalog::Runtime::Cloudflare);
        let mut overlay = std::collections::BTreeMap::new();
        overlay.insert("HOSTED_INSTANCE".into(), "false".into());
        overlay.insert("WATCHDOG_RUNTIME".into(), "native".into());
        overlay.insert("PRIVATE_NETWORK_PROFILE".into(), "true".into());
        overlay.insert("CHECK_CONCURRENCY".into(), "6".into());
        overlay.insert(
            "WATCHDOG_REVISION".into(),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        );
        overlay.insert("ORDERS_URL".into(), "https://example.com/ready".into());
        let mut credentials = std::collections::HashMap::new();
        credentials.insert(
            "cred-sender-orders".into(),
            "nsec1examplekeymaterial".into(),
        );
        overlay.insert("ORDERS_URL".into(), "cred-sender-orders".into());
        let resolved = |key: &str| {
            watchdog_core::operator::resolve_setting(
                key,
                &|name| vars.get(name).cloned().unwrap_or_default(),
                &overlay,
                &credentials,
            )
        };
        let settings = watchdog_core::settings::load_settings(|key: &str| resolved(key));
        assert!(settings.hosted);
        assert!(!settings.pins_dns);
        assert!(!settings.private_network);
        assert_eq!(
            settings.concurrency,
            i64::from(watchdog_core::hosted::LIMITS.max_concurrency)
        );
        assert_eq!(
            settings.build_id,
            "0123456789abcdef0123456789abcdef01234567"
        );
        assert!(resolved("ORDERS_URL").is_empty());
        assert!(!resolved("ORDERS_URL").contains("nsec1"));

        let mut spec = plain_spec();
        spec.url_var = "ORDERS_URL".into();
        spec.bearer_secret = None;
        spec.expected_path = "/ready".into();
        let budget = ProbeBudget {
            default_timeout_ms: 1_000,
            cycle_remaining_ms: 5_000,
        };
        for target in [
            "https://example.com/ready",
            "https://127.0.0.1/ready",
            "https://169.254.169.254/ready",
            "https://metadata.google.internal/ready",
            "http://169.254.169.254/latest",
            "https://orders.example/ready",
        ] {
            let http = scripted([]);
            let check = run_http(
                &spec,
                target,
                settings.private_network,
                settings.pins_dns,
                budget,
                &|_| String::new(),
                &http,
                settings.hosted,
            )
            .await;
            assert_eq!(
                check.status,
                MonitorStatus::Misconfigured,
                "{target}: {}",
                check.summary
            );
            assert!(http.requests.borrow().is_empty(), "{target}");
        }

        let http = scripted([Ok(ProbeResponse {
            status: 302,
            headers: HashMap::from([("location".into(), "https://evil.example/ready".into())]),
            body: Vec::new(),
            too_large: false,
        })]);
        let redirected = run_http(
            &spec,
            "https://1.1.1.1/ready",
            settings.private_network,
            settings.pins_dns,
            budget,
            &|_| String::new(),
            &http,
            settings.hosted,
        )
        .await;
        assert_eq!(redirected.status, MonitorStatus::Misconfigured);
        assert!(redirected.summary.contains("hosted probe"));
        assert_eq!(http.requests.borrow().len(), 1);

        let mut tcp = monitor_by_id("sfs-blastr").unwrap();
        tcp.kind = watchdog_core::CheckKind::Tcp;
        tcp.http = None;
        tcp.net = Some(watchdog_core::NetCheckSpec::Tcp(
            watchdog_core::TcpCheckSpec {
                address_var: "ORDERS_ADDRESS".into(),
                timeout_ms: None,
            },
        ));
        let http = scripted([]);
        let blocked = probe_monitor(
            &tcp,
            &|_| "example.com:443".into(),
            &ProbeContext {
                private_network: settings.private_network,
                budget,
                now: 0,
                stale_seconds: settings.stale_seconds,
                progress_seconds: settings.progress_seconds,
                heartbeat: None,
                dns_resolver: &settings.dns_resolver,
                pins_dns: settings.pins_dns,
                hosted: settings.hosted,
            },
            &http,
        )
        .await;
        assert_eq!(blocked.status, MonitorStatus::Misconfigured);
        assert!(http.requests.borrow().is_empty());

        let keys: Vec<_> = (0..4)
            .map(|_| nostr::prelude::Keys::generate().public_key().to_hex())
            .collect();
        let listed = keys
            .iter()
            .map(|hex| format!("\"{hex}\""))
            .collect::<Vec<_>>()
            .join(",");
        let recipients = format!(r#"{{"orders":[{listed}]}}"#);
        let fanout = crate::nip17::authorized_recipients(
            &|key| {
                if key == "PROJECT_RECIPIENTS" {
                    return recipients.clone();
                }
                if watchdog_core::trust::process_owned(key) {
                    return resolved(key);
                }
                String::new()
            },
            "orders",
        );
        assert_eq!(fanout, Err("recipient_limit"));
    }

    #[tokio::test]
    async fn a_trusted_hostname_is_fetched_when_cloudflare_cannot_pin_dns() {
        let mut spec = plain_spec();
        spec.url_var = "OPERATOR_URL_ORDERS_API".into();
        spec.expected_path = "/health".into();
        spec.bearer_secret = None;
        let budget = ProbeBudget {
            default_timeout_ms: 1_000,
            cycle_remaining_ms: 5_000,
        };
        let http = scripted([Ok(ProbeResponse {
            status: 200,
            headers: HashMap::new(),
            body: Vec::new(),
            too_large: false,
        })]);
        let check = run_http(
            &spec,
            "https://example.com/health",
            false,
            false,
            budget,
            &|_| String::new(),
            &http,
            false,
        )
        .await;
        assert_eq!(http.requests.borrow().len(), 1, "{}", check.summary);
        assert!(!check.summary.contains("does not prevent"));
        let hosted = scripted([Ok(ProbeResponse {
            status: 200,
            headers: HashMap::new(),
            body: Vec::new(),
            too_large: false,
        })]);
        let refused = run_http(
            &spec,
            "https://example.com/health",
            false,
            false,
            budget,
            &|_| String::new(),
            &hosted,
            true,
        )
        .await;
        assert!(
            refused.summary.contains("cannot pin DNS"),
            "{}",
            refused.summary
        );
        assert!(
            refused.summary.contains("does not prevent"),
            "{}",
            refused.summary
        );
        assert!(!refused.summary.contains("prevents DNS rebinding"));
        assert!(hosted.requests.borrow().is_empty());
    }

    async fn probe_spec(
        spec: HttpCheckSpec,
        responses: impl IntoIterator<Item = Result<ProbeResponse, String>>,
        cycle_remaining_ms: i64,
    ) -> (CheckResult, Vec<ProbeRequest>) {
        let http = scripted(responses);
        let result = run_http(
            &spec,
            "https://orders.example/ready",
            false,
            true,
            ProbeBudget {
                default_timeout_ms: 5_000,
                cycle_remaining_ms,
            },
            &|_| String::new(),
            &http,
            false,
        )
        .await;
        assert!(http.responses.borrow().is_empty());
        (result, http.requests.into_inner())
    }

    fn plain_spec() -> HttpCheckSpec {
        let spec = monitor_by_id("sfs-blastr").unwrap().http.unwrap();
        assert!(spec.timeout_ms.is_none() && spec.liveness.is_none());
        spec
    }

    #[tokio::test]
    async fn any_check_can_ask_for_a_liveness_fallback() {
        let mut spec = plain_spec();
        spec.liveness = Some(watchdog_core::LivenessFallback {
            path: "/livez".into(),
            expected_body: "alive".into(),
            timeout_ms: 500,
        });
        let (result, requests) = probe_spec(
            spec,
            [Err("probe_timeout".into()), response(200, " alive\n")],
            20_000,
        )
        .await;
        assert_eq!(result.status, MonitorStatus::Down);
        assert_eq!(
            result.summary,
            "The service readiness timed out after 5 seconds. The service is responding."
        );
        assert_eq!(requests[0].timeout.as_millis(), 5_000);
        assert_eq!(requests[1].url, "https://orders.example/livez");
        assert!(requests[1].timeout.as_millis() <= 500);
    }

    #[tokio::test]
    async fn a_check_can_set_its_own_timeout_without_a_liveness_fallback() {
        let mut spec = plain_spec();
        spec.timeout_ms = Some(8_000);
        spec.service = Some("Orders".into());
        let (result, requests) =
            probe_spec(spec.clone(), [Err("probe_timeout".into())], 20_000).await;
        assert_eq!(result.status, MonitorStatus::Down);
        assert_eq!(
            result.summary,
            "Orders readiness timed out after 8 seconds."
        );
        assert_eq!(requests.len(), 1);
        assert!(requests[0].timeout.as_millis() > 5_000);
        assert!(requests[0].timeout.as_millis() <= 8_000);

        // A cycle that ends first reports that, not an outage.
        let (result, requests) = probe_spec(spec, [Err("probe_timeout".into())], 3_000).await;
        assert_eq!(result.status, MonitorStatus::Unknown);
        assert_eq!(result.error_class.as_deref(), Some("budget"));
        assert!(requests[0].timeout.as_millis() <= 3_000);
    }

    #[tokio::test]
    async fn a_503_names_only_the_dependencies_the_catalog_lists() {
        let mut spec = plain_spec();
        spec.dependencies = vec![watchdog_core::DependencyCheck {
            name: "queue".into(),
            label: "job queue unavailable".into(),
            errors: vec![("timeout".into(), "job queue timed out".into())],
        }];
        let (result, requests) = probe_spec(
            spec.clone(),
            [response(
                503,
                r#"{"checks":{"queue":false,"queueError":"timeout","cache":false},"failedChecks":["secret detail"]}"#,
            )],
            20_000,
        )
        .await;
        assert_eq!(result.status, MonitorStatus::Down);
        assert_eq!(
            result.summary,
            "The service readiness returned HTTP 503 (job queue timed out)."
        );
        assert_eq!(requests.len(), 1);

        let (result, _) = probe_spec(
            spec,
            [response(503, r#"{"failedChecks":["queue"]}"#)],
            20_000,
        )
        .await;
        assert_eq!(
            result.summary,
            "The service readiness returned HTTP 503 (job queue unavailable)."
        );
    }

    async fn blossom(
        responses: impl IntoIterator<Item = Result<ProbeResponse, String>>,
        cycle_remaining_ms: i64,
    ) -> (CheckResult, Vec<ProbeRequest>) {
        let http = scripted(responses);
        let monitor = monitor_by_id("sfs-blossom").unwrap();
        let get = |_: &str| "https://blossom.example.com/ready?source=watchdog".to_string();
        let result = probe_monitor(
            &monitor,
            &get,
            &ProbeContext {
                private_network: false,
                budget: ProbeBudget {
                    default_timeout_ms: 5_000,
                    cycle_remaining_ms,
                },
                now: 0,
                stale_seconds: 0,
                progress_seconds: 0,
                heartbeat: None,
                dns_resolver: "",
                pins_dns: true,
                hosted: false,
            },
            &http,
        )
        .await;
        assert!(http.responses.borrow().is_empty());
        (result, http.requests.into_inner())
    }

    #[tokio::test]
    async fn blossom_uses_a_longer_ready_timeout_and_checks_liveness_on_failure() {
        let (result, requests) =
            blossom([Err("probe_timeout".into()), response(200, "OK")], 13_000).await;
        assert_eq!(result.status, MonitorStatus::Down);
        assert_eq!(result.error_class.as_deref(), Some("timeout"));
        assert_eq!(
            result.summary,
            "Blossom readiness timed out after 10 seconds. Blossom is responding."
        );
        assert!(requests[0].timeout.as_millis() > 5_000);
        assert!(requests[0].timeout.as_millis() <= 10_000);
        assert_eq!(requests[1].url, "https://blossom.example.com/health");
        assert!(requests[1].timeout.as_millis() <= 1_000);
        assert!(!requests[1].headers.contains_key("authorization"));
    }

    #[tokio::test]
    async fn blossom_reports_allowlisted_dependencies_and_requires_a_real_liveness_response() {
        let (result, _) = blossom([
            response(503, r#"{"status":"not_ready","checks":{"storage":false,"storageError":"access_denied","policy":"unavailable","policyError":"timeout"},"failedChecks":["pending_commits","sensitive response text"]}"#),
            response(200, "proxy error page"),
        ], 13_000).await;
        assert_eq!(result.status, MonitorStatus::Down);
        assert!(result
            .summary
            .contains("R2 storage access denied, upload policy timed out, pending commit backlog"));
        assert!(result.summary.contains("liveness could not be confirmed"));
        assert!(!result.summary.contains("sensitive response text"));
    }

    #[tokio::test]
    async fn blossom_distinguishes_a_short_check_cycle_from_a_full_timeout() {
        let (result, requests) =
            blossom([Err("probe_timeout".into()), response(200, "OK")], 7_000).await;
        assert_eq!(result.status, MonitorStatus::Unknown);
        assert_eq!(result.error_class.as_deref(), Some("budget"));
        assert!(requests[0].timeout.as_millis() <= 6_000);
    }

    #[tokio::test]
    async fn blossom_skips_liveness_after_a_successful_readiness_probe() {
        let (result, requests) = blossom([response(200, r#"{"status":"ready"}"#)], 11_000).await;
        assert_eq!(result.status, MonitorStatus::Healthy);
        assert_eq!(requests.len(), 1);
    }

    #[tokio::test]
    async fn an_esplora_check_reads_only_the_tip_and_stops_when_the_height_is_not_a_number() {
        let hash = "ab".repeat(32);
        let block = format!(r#"{{"id":"{hash}","timestamp":1700000000}}"#);
        let mut monitor = protocol_monitor(watchdog_core::CheckKind::Esplora, None, None);
        monitor.esplora = Some(EsploraSpec {
            url_var: "ESPLORA_URL".into(),
            max_tip_age_seconds: 5_400,
        });
        let get = |key: &str| {
            if key == "ESPLORA_URL" {
                "https://esplora.example/api".into()
            } else {
                String::new()
            }
        };
        let mut context = protocol_context();
        context.now = 1_700_000_100_000;
        let http = scripted([
            response(200, "800000"),
            response(200, &hash),
            response(200, &block),
        ]);
        let result = probe_monitor(&monitor, &get, &context, &http).await;
        assert_eq!(result.status, MonitorStatus::Healthy);
        assert!(result.summary.contains("800000"));
        assert!(result.summary.contains("1 minute"));
        assert!(!result.summary.contains(&hash));
        let urls: Vec<_> = http
            .requests
            .borrow()
            .iter()
            .map(|request| request.url.clone())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://esplora.example/api/blocks/tip/height".to_string(),
                "https://esplora.example/api/blocks/tip/hash".to_string(),
                format!("https://esplora.example/api/block/{hash}"),
            ]
        );

        let address = scripted([response(200, "800000")]);
        let lookup = |_: &str| "https://esplora.example/address/bc1qexample".to_string();
        let refused = probe_monitor(&monitor, &lookup, &context, &address).await;
        assert_eq!(refused.status, MonitorStatus::Misconfigured);
        assert!(refused.summary.contains("does not look up"));
        assert!(address.requests.borrow().is_empty());

        let broken = scripted([response(200, "nope")]);
        let early = probe_monitor(&monitor, &get, &context, &broken).await;
        assert_eq!(early.error_class.as_deref(), Some("protocol"));
        assert_eq!(broken.requests.borrow().len(), 1);

        let old = format!(r#"{{"id":"{hash}","timestamp":1600000000}}"#);
        let lagged = scripted([
            response(200, "800000"),
            response(200, &hash),
            response(200, &old),
        ]);
        let stale = probe_monitor(&monitor, &get, &context, &lagged).await;
        assert_eq!(stale.error_class.as_deref(), Some("sync_lag"));
        assert_eq!(lagged.requests.borrow().len(), 3);
    }

    fn protocol_monitor(
        kind: watchdog_core::CheckKind,
        nostr: Option<NostrRelaySpec>,
        blossom: Option<BlossomSpec>,
    ) -> MonitorDefinition {
        MonitorDefinition {
            id: "shop-check".into(),
            project_id: "shop".into(),
            kind,
            display_name: "Shop check".into(),
            enable_var: "ENABLE_SHOP_CHECK".into(),
            interval_seconds: 60,
            failure_threshold: 2,
            recovery_threshold: 2,
            unknown_threshold: 2,
            severity: watchdog_core::Severity::Warning,
            incident_on_degraded: false,
            runbook_path: "/shop".into(),
            http: None,
            net: None,
            nostr,
            blossom,
            chain: None,
            esplora: None,
            version_vendor: None,
            public: false,
        }
    }

    fn chain_monitor(kind: watchdog_core::CheckKind, chain: ChainCheckSpec) -> MonitorDefinition {
        let mut monitor = protocol_monitor(kind, None, None);
        monitor.chain = Some(chain);
        monitor
    }

    async fn probe_protocol(
        monitor: MonitorDefinition,
        get: impl Fn(&str) -> String,
        responses: impl IntoIterator<Item = Result<ProbeResponse, String>>,
    ) -> (CheckResult, Vec<ProbeRequest>) {
        let http = scripted(responses);
        let result = probe_monitor(
            &monitor,
            &get,
            &ProbeContext {
                private_network: false,
                budget: ProbeBudget {
                    default_timeout_ms: 5_000,
                    cycle_remaining_ms: 20_000,
                },
                now: 0,
                stale_seconds: 0,
                progress_seconds: 0,
                heartbeat: None,
                dns_resolver: "",
                pins_dns: true,
                hosted: false,
            },
            &http,
        )
        .await;
        (result, http.requests.into_inner())
    }

    #[tokio::test]
    async fn a_relay_check_reads_nip11_over_https_and_rejects_ws() {
        let monitor = protocol_monitor(
            watchdog_core::CheckKind::NostrRelay,
            Some(NostrRelaySpec {
                url_var: "RELAY_URL".into(),
                require_nips: vec![11],
                max_latency_ms: None,
                expect_auth: None,
                active: false,
                identity_var: String::new().into(),
            }),
            None,
        );
        let (result, requests) = probe_protocol(
            monitor.clone(),
            |key| {
                if key == "RELAY_URL" {
                    "wss://relay.example".into()
                } else {
                    String::new()
                }
            },
            [response(200, r#"{"supported_nips":[1,11]}"#)],
        )
        .await;
        assert_eq!(result.status, MonitorStatus::Healthy);
        assert!(result.summary.contains("EOSE"));
        assert!(result.summary.contains("AUTH is not required"));
        assert_eq!(requests[0].url, "https://relay.example/");
        assert_eq!(
            requests[0].headers.get("accept").map(String::as_str),
            Some("application/nostr+json")
        );
        let (insecure, requests) = probe_protocol(
            monitor,
            |_| "ws://relay.example".into(),
            [response(200, "{}")],
        )
        .await;
        assert_eq!(insecure.status, MonitorStatus::Misconfigured);
        assert!(requests.is_empty());
    }

    #[tokio::test]
    async fn a_relay_http_failure_is_not_a_protocol_failure() {
        let monitor = protocol_monitor(
            watchdog_core::CheckKind::NostrRelay,
            Some(NostrRelaySpec {
                url_var: "RELAY_URL".into(),
                require_nips: vec![1],
                max_latency_ms: None,
                expect_auth: None,
                active: false,
                identity_var: String::new().into(),
            }),
            None,
        );
        let (transport, _) = probe_protocol(
            monitor.clone(),
            |_| "https://relay.example".into(),
            [response(500, "upstream")],
        )
        .await;
        assert_eq!(transport.error_class.as_deref(), Some("http"));
        let (protocol, _) = probe_protocol(
            monitor,
            |_| "https://relay.example".into(),
            [response(200, "<html></html>")],
        )
        .await;
        assert_eq!(protocol.error_class.as_deref(), Some("protocol"));
    }

    fn quiet_subscription() -> Result<RelaySubscription, String> {
        Ok(RelaySubscription {
            progress: RelayProgress::default(),
            latency_ms: 12,
        })
    }

    #[tokio::test]
    async fn a_relay_without_eose_is_not_healthy_and_a_connect_failure_is_transport() {
        let monitor = protocol_monitor(
            watchdog_core::CheckKind::NostrRelay,
            Some(NostrRelaySpec {
                url_var: "RELAY_URL".into(),
                require_nips: vec![1],
                max_latency_ms: None,
                expect_auth: None,
                active: false,
                identity_var: String::new().into(),
            }),
            None,
        );
        let get = |_: &str| "wss://relay.example".to_string();
        let open = scripted_session(
            [response(200, r#"{"supported_nips":[1]}"#)],
            quiet_subscription(),
        );
        let result = probe_monitor(&monitor, &get, &protocol_context(), &open).await;
        assert_eq!(result.error_class.as_deref(), Some("protocol"));
        assert!(result.summary.contains("EOSE"));
        assert_ne!(result.status, MonitorStatus::Healthy);
        let failed = scripted_session(
            [response(200, r#"{"supported_nips":[1]}"#)],
            Err("relay_connect_failed".into()),
        );
        let transport = probe_monitor(&monitor, &get, &protocol_context(), &failed).await;
        assert_eq!(transport.error_class.as_deref(), Some("network"));
        let mismatched = scripted_session(
            [response(
                200,
                r#"{"supported_nips":[1],"limitation":{"auth_required":true}}"#,
            )],
            answered(),
        );
        let mut expecting = monitor;
        expecting.nostr.as_mut().unwrap().expect_auth = Some(false);
        let auth = probe_monitor(&expecting, &get, &protocol_context(), &mismatched).await;
        assert!(auth.summary.contains("does not match"));
    }

    #[tokio::test]
    async fn an_active_relay_publishes_once_after_eose_and_stops_when_refused() {
        use nostr::nips::nip19::ToBech32;
        let keys = nostr::prelude::Keys::generate();
        let nsec = keys.secret_key().to_bech32().expect("nsec");
        let mut monitor = protocol_monitor(
            watchdog_core::CheckKind::NostrRelay,
            Some(NostrRelaySpec {
                url_var: "RELAY_URL".into(),
                require_nips: vec![1],
                max_latency_ms: None,
                expect_auth: None,
                active: true,
                identity_var: "RELAY_TEST_NSEC".into(),
            }),
            None,
        );
        monitor.interval_seconds = 300;
        let get = |key: &str| match key {
            "RELAY_URL" => "wss://relay.example".into(),
            "RELAY_TEST_NSEC" => nsec.clone(),
            _ => String::new(),
        };
        let skipped = scripted_session(
            [response(200, r#"{"supported_nips":[1]}"#)],
            quiet_subscription(),
        );
        let early = probe_monitor(&monitor, &get, &protocol_context(), &skipped).await;
        assert_eq!(early.error_class.as_deref(), Some("protocol"));
        assert_eq!(skipped.published.get(), 0);

        let refused_http =
            scripted_session([response(200, r#"{"supported_nips":[1]}"#)], answered());
        *refused_http.publication.borrow_mut() = Some(RelayPublication {
            accepted: false,
            fetched: None,
        });
        let refused = probe_monitor(&monitor, &get, &protocol_context(), &refused_http).await;
        assert_eq!(refused.error_class.as_deref(), Some("refused"));
        assert!(refused.summary.contains("not fetched"));
        assert_eq!(refused_http.published.get(), 1);

        let echoed = scripted_session([response(200, r#"{"supported_nips":[1]}"#)], answered());
        *echoed.publication.borrow_mut() = Some(RelayPublication {
            accepted: true,
            fetched: None,
        });
        let fetched = probe_monitor(&monitor, &get, &protocol_context(), &echoed).await;
        assert_eq!(fetched.status, MonitorStatus::Healthy);
        assert!(fetched.summary.contains("returned"));
        assert_eq!(echoed.published.get(), 1);
        assert!(!fetched.summary.contains("nsec"));
    }

    fn protocol_context() -> ProbeContext<'static> {
        ProbeContext {
            private_network: false,
            budget: ProbeBudget {
                default_timeout_ms: 5_000,
                cycle_remaining_ms: 20_000,
            },
            now: 0,
            stale_seconds: 0,
            progress_seconds: 0,
            heartbeat: None,
            dns_resolver: "",
            pins_dns: true,
            hosted: false,
        }
    }

    #[tokio::test]
    async fn a_blossom_check_compares_the_body_to_the_expected_digest() {
        let digest = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        let monitor = protocol_monitor(
            watchdog_core::CheckKind::Blossom,
            None,
            Some(BlossomSpec {
                url_var: "BLOB_URL".into(),
                sha256_var: "BLOB_SHA256".into(),
                max_bytes: 1024,
                upload: false,
                identity_var: String::new().into(),
            }),
        );
        let get = |key: &str| match key {
            "BLOB_URL" => "https://cdn.example/blob".into(),
            "BLOB_SHA256" => digest.into(),
            _ => String::new(),
        };
        let (result, requests) =
            probe_protocol(monitor.clone(), get, [response(200, "hello")]).await;
        assert_eq!(result.status, MonitorStatus::Healthy);
        assert_eq!(requests[0].url, "https://cdn.example/blob");
        let (wrong, _) = probe_protocol(
            monitor,
            |key| match key {
                "BLOB_URL" => "https://cdn.example/blob".into(),
                _ => "ab".repeat(32),
            },
            [response(200, "hello")],
        )
        .await;
        assert_eq!(wrong.error_class.as_deref(), Some("content_integrity"));
        assert!(requests.iter().all(|request| request.method == "GET"));
        assert!(requests.iter().all(|request| request.body.is_empty()));
    }

    #[tokio::test]
    async fn a_blossom_fixture_covers_upload_refusal_sharing_and_a_unique_delete() {
        use nostr::nips::nip19::ToBech32;
        let keys = nostr::prelude::Keys::generate();
        let nsec = keys.secret_key().to_bech32().expect("nsec");
        let pubkey = keys.public_key().to_hex();
        let url = "https://fixture.example/named-prefix/customer.bin";

        let refused = run_upload(&nsec, url, BlobFixture::refuse(401)).await;
        assert_eq!(refused.0.error_class.as_deref(), Some("auth"));
        assert!(refused.0.summary.contains("refused"));
        assert!(refused.1.iter().all(|request| request.method != "DELETE"));
        assert_eq!(refused.1.len(), 1);

        let forbidden = run_upload(&nsec, url, BlobFixture::refuse(403)).await;
        assert_eq!(forbidden.0.error_class.as_deref(), Some("policy"));
        assert!(forbidden.1.iter().all(|request| request.method != "DELETE"));

        let shared = run_upload(&nsec, url, BlobFixture::shared(pubkey.clone())).await;
        assert_eq!(shared.0.error_class.as_deref(), Some("shared"));
        assert!(shared.0.summary.contains("shared"));
        assert!(shared.1.iter().all(|request| request.method != "DELETE"));
        assert_eq!(shared.1[0].method, "PUT");
        assert!(shared.1[0].url.ends_with("/upload"));
        assert!(!shared.1[0].url.contains("named-prefix"));

        let unclear = run_upload(&nsec, url, BlobFixture::unclear()).await;
        assert_eq!(unclear.0.error_class.as_deref(), Some("ownership"));
        assert!(unclear.0.summary.contains("ownership is unclear"));
        assert!(unclear.1.iter().all(|request| request.method != "DELETE"));

        let mismatched = run_upload(&nsec, url, BlobFixture::mismatch(pubkey.clone())).await;
        assert_eq!(
            mismatched.0.error_class.as_deref(),
            Some("content_integrity")
        );
        assert!(mismatched.0.summary.contains("does not match"));
        assert!(mismatched.0.summary.contains("Delete was skipped"));
        assert_eq!(
            mismatched
                .1
                .iter()
                .map(|request| request.method)
                .collect::<Vec<_>>(),
            vec!["PUT", "GET"]
        );

        let unique = run_upload(&nsec, url, BlobFixture::unique(pubkey)).await;
        assert_eq!(unique.0.status, MonitorStatus::Healthy);
        assert!(unique.0.summary.contains("deleted"));
        assert_eq!(
            unique
                .1
                .iter()
                .map(|request| request.method)
                .collect::<Vec<_>>(),
            vec!["PUT", "GET", "DELETE"]
        );
        let digest = watchdog_core::protocol::blossom_digest(&unique.1[0].body);
        assert_eq!(
            unique.1[0].headers.get("x-sha-256").map(String::as_str),
            Some(digest.as_str())
        );
        assert!(unique.1[1].url.ends_with(&format!("/{digest}")));
        assert!(unique.1[2].url.ends_with(&format!("/{digest}")));
        assert!(unique.1[2].body.is_empty());
        assert_eq!(unique.1[2].url, unique.1[1].url);
        for request in &unique.1 {
            let header = request.headers.get("authorization").map(String::as_str);
            if request.method == "GET" {
                assert!(header.is_none());
            } else {
                let header = header.expect("auth");
                assert!(header.starts_with("Nostr "));
                assert!(!header.contains("nsec"));
                assert!(!header.contains(&nsec));
            }
            assert!(!request.url.contains("named-prefix"));
        }

        let blocked = BlobFixture::unique(keys.public_key().to_hex());
        let monitor = upload_monitor();
        let get = |key: &str| match key {
            "BLOB_URL" => "https://blossom-api.smartflow.social/ready".into(),
            "BLOSSOM_TEST_NSEC" => nsec.clone(),
            _ => String::new(),
        };
        let result = probe_monitor(&monitor, &get, &protocol_context(), &blocked).await;
        assert_eq!(result.error_class.as_deref(), Some("misconfigured"));
        assert!(result.summary.contains("SmartFlowSocial"));
        assert!(blocked.requests.borrow().is_empty());
    }

    fn upload_monitor() -> MonitorDefinition {
        protocol_monitor(
            watchdog_core::CheckKind::Blossom,
            None,
            Some(BlossomSpec {
                url_var: "BLOB_URL".into(),
                sha256_var: String::new().into(),
                max_bytes: 65_536,
                upload: true,
                identity_var: "BLOSSOM_TEST_NSEC".into(),
            }),
        )
    }

    async fn run_upload(
        nsec: &str,
        url: &str,
        http: BlobFixture,
    ) -> (CheckResult, Vec<ProbeRequest>) {
        let monitor = upload_monitor();
        let get = |key: &str| match key {
            "BLOB_URL" => url.to_string(),
            "BLOSSOM_TEST_NSEC" => nsec.to_string(),
            _ => String::new(),
        };
        let result = probe_monitor(&monitor, &get, &protocol_context(), &http).await;
        (result, http.requests.into_inner())
    }

    struct BlobFixture {
        mode: BlobMode,
        pubkey: String,
        requests: RefCell<Vec<ProbeRequest>>,
    }

    enum BlobMode {
        Refuse(u16),
        Shared,
        Unclear,
        Unique,
        Mismatch,
    }

    impl BlobFixture {
        fn refuse(status: u16) -> Self {
            Self::new(BlobMode::Refuse(status), String::new())
        }

        fn shared(pubkey: String) -> Self {
            Self::new(BlobMode::Shared, pubkey)
        }

        fn unclear() -> Self {
            Self::new(BlobMode::Unclear, String::new())
        }

        fn unique(pubkey: String) -> Self {
            Self::new(BlobMode::Unique, pubkey)
        }

        fn mismatch(pubkey: String) -> Self {
            Self::new(BlobMode::Mismatch, pubkey)
        }

        fn new(mode: BlobMode, pubkey: String) -> Self {
            Self {
                mode,
                pubkey,
                requests: RefCell::new(Vec::new()),
            }
        }

        fn upload_response(&self, digest: &str, len: usize) -> ProbeResponse {
            let url = format!("https://fixture.example/named-prefix/{digest}.bin");
            let mut body = serde_json::json!({
                "url": url,
                "sha256": digest,
                "size": len,
                "type": "application/octet-stream",
                "uploaded": 1_725_105_921_u64,
            });
            let status = match &self.mode {
                BlobMode::Refuse(status) => {
                    return ProbeResponse {
                        status: *status,
                        headers: HashMap::new(),
                        body: Vec::new(),
                        too_large: false,
                    };
                }
                BlobMode::Shared => {
                    body["pubkey"] = serde_json::json!(self.pubkey);
                    body["uploaders"] = serde_json::json!(2);
                    200
                }
                BlobMode::Unclear => 201,
                BlobMode::Unique | BlobMode::Mismatch => {
                    body["pubkey"] = serde_json::json!(self.pubkey);
                    body["uploaders"] = serde_json::json!(1);
                    201
                }
            };
            ProbeResponse {
                status,
                headers: HashMap::new(),
                body: body.to_string().into_bytes(),
                too_large: false,
            }
        }
    }

    impl HttpClient for BlobFixture {
        async fn send(&self, request: ProbeRequest) -> Result<ProbeResponse, String> {
            let method = request.method;
            let bytes = request.body.clone();
            self.requests.borrow_mut().push(request);
            match method {
                "PUT" => {
                    let digest = watchdog_core::protocol::blossom_digest(&bytes);
                    Ok(self.upload_response(&digest, bytes.len()))
                }
                "GET" => {
                    let body = if matches!(self.mode, BlobMode::Mismatch) {
                        b"not-the-uploaded-bytes".to_vec()
                    } else {
                        bytes_of_last_put(&self.requests)
                    };
                    Ok(ProbeResponse {
                        status: 200,
                        headers: HashMap::new(),
                        body,
                        too_large: false,
                    })
                }
                "DELETE" => Ok(ProbeResponse {
                    status: 204,
                    headers: HashMap::new(),
                    body: Vec::new(),
                    too_large: false,
                }),
                _ => Err("unexpected blossom method".into()),
            }
        }
    }

    fn bytes_of_last_put(requests: &RefCell<Vec<ProbeRequest>>) -> Vec<u8> {
        requests
            .borrow()
            .iter()
            .rev()
            .find(|request| request.method == "PUT")
            .map(|request| request.body.clone())
            .unwrap_or_default()
    }
}
