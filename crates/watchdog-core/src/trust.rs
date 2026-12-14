//! The process trust policy.
//!
//! A hosted customer, a catalog document, an operator layer, and an opened
//! credential are not the runtime. This policy is loaded from the process
//! configuration after the runtime has stamped its own identity. Callers pass
//! that map. They do not pass a catalog overlay.

use std::collections::HashMap;

use crate::catalog::{CatalogTrust, Runtime};
use crate::hosted::{CredentialPurpose, IssuedGrant, LIMITS};
use crate::settings::{build_id, config_alias, CONFIG_KEYS};

/// Settings a catalog, an overlay, or a credential reference must not replace.
const PROCESS_OWNED: &[&str] = &[
    "HOSTED_INSTANCE",
    "WATCHDOG_OPERATOR_TRUST",
    "HOSTED_ISSUED_CREDENTIALS",
    "WATCHDOG_RUNTIME",
    "WATCHDOG_REVISION",
    "OPERATOR_TOKEN",
    "MARMOT_OPERATOR_TOKEN",
    "CATALOG_SEAL_KEY",
    "MARMOT_STORAGE_KEY",
    "STATUS_READ_TOKEN",
    "STATUS_READER_TOKEN",
    "STATUS_SIGNING_SECRET",
    "STATUS_SIGNING_KEY",
    "WATCHDOG_STATE_KEY",
    "ADMIN_NPUB",
    "PRIVATE_NETWORK_PROFILE",
    "CHECK_CONCURRENCY",
    "CHECK_TIMEOUT_MS",
    "DNS_RESOLVER_URL",
    "PROBE_PEER_TOKEN",
    "PROBE_PEERS",
    "DEADMAN_URL",
    "ACK_LINK_SECRET",
    "WEBHOOK_SIGNING_SECRET",
    "GITHUB_TOKEN",
];

/// Source marker for a hosted process with no accepted catalog. It is not the
/// built-in catalog.
pub const HOSTED_IDLE: &str = "hosted-idle";

/// Whether `key` is fixed by the process. Overlay and credentials lose.
pub fn process_owned(key: &str) -> bool {
    PROCESS_OWNED.contains(&key)
}

/// `HOSTED_INSTANCE=true` or `WATCHDOG_OPERATOR_TRUST=hosted` on the process.
pub fn selected(get: &impl Fn(&str) -> String) -> bool {
    get("HOSTED_INSTANCE") == "true" || get("WATCHDOG_OPERATOR_TRUST") == "hosted"
}

/// The runtime writes its own identity. A binding cannot choose the other one.
pub fn stamp_runtime(vars: &mut HashMap<String, String>, runtime: Runtime) {
    let name = match runtime {
        Runtime::Cloudflare => "cloudflare",
        Runtime::Native => "native",
    };
    vars.insert("WATCHDOG_RUNTIME".into(), name.into());
}

pub fn pins_dns(runtime: Runtime) -> bool {
    runtime != Runtime::Cloudflare
}

/// Keys the Worker copies out of its bindings. A name that is not here is
/// invisible to the Worker, including `HOSTED_INSTANCE` when it was missing
/// from [`CONFIG_KEYS`].
pub fn retain_process_bindings(
    present: impl Fn(&str) -> Option<String>,
) -> HashMap<String, String> {
    let mut vars = HashMap::new();
    for key in CONFIG_KEYS {
        let Some(value) = present(key) else {
            continue;
        };
        let canonical = config_alias(key).unwrap_or(key);
        vars.entry(canonical.to_string()).or_insert(value);
    }
    vars
}

/// Concurrency the process asked for, capped by the hosted planner when this
/// process is hosted. An overlay cannot raise it.
pub fn concurrency_limit(get: &impl Fn(&str) -> String) -> i64 {
    let raw = get("CHECK_CONCURRENCY");
    let parsed = if raw.is_empty() {
        4
    } else {
        raw.parse::<i64>().unwrap_or(4)
    };
    let requested = parsed.clamp(1, 6);
    if selected(get) {
        requested.min(i64::from(LIMITS.max_concurrency))
    } else {
        requested
    }
}

/// One immutable policy for publication, install, and probe execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePolicy {
    pub hosted: bool,
    pub runtime: Runtime,
    pub pins_dns: bool,
    pub private_network: bool,
    pub revision: String,
    pub max_concurrency: u32,
    pub issued: Vec<IssuedGrant>,
}

impl RuntimePolicy {
    /// `process` reads the stamped process map, never an overlay.
    pub fn load(process: impl Fn(&str) -> String, runtime: Runtime) -> Self {
        let hosted = selected(&process);
        let private_network = !hosted && process("PRIVATE_NETWORK_PROFILE") == "true";
        let max_concurrency = u32::try_from(concurrency_limit(&process)).unwrap_or(1);
        Self {
            hosted,
            runtime,
            pins_dns: pins_dns(runtime),
            private_network,
            revision: build_id(&process("WATCHDOG_REVISION")),
            max_concurrency,
            issued: if hosted {
                issued_grants(&process("HOSTED_ISSUED_CREDENTIALS"))
            } else {
                Vec::new()
            },
        }
    }

    /// A trusted install. Catalog tests and the self-hosted store path use this.
    pub fn trusted(runtime: Runtime) -> Self {
        Self::load(|_| String::new(), runtime)
    }

    /// Validates `document` with this policy's trust. A hosted process never
    /// accepts an operator layer or a self-hosted binding.
    pub fn admit_document(&self, document: &str) -> Result<(), String> {
        let trust = if self.hosted {
            CatalogTrust::Hosted {
                grants: &self.issued,
            }
        } else {
            CatalogTrust::SelfHosted
        };
        crate::catalog::validate_catalog(document, self.runtime, trust)
    }

    /// Hosted routes that would publish a trusted self-hosted catalog.
    pub fn route_block(&self, action: &str) -> Option<&'static str> {
        if !self.hosted {
            return None;
        }
        match action {
            "project" | "monitor" | "monitor-edit" | "pause" | "resume" | "remove" | "route"
            | "import" | "bind-test" => Some("a hosted instance does not accept an operator layer"),
            "generate" | "import-credential" | "rotate" | "recover" | "backup" => {
                Some("a hosted instance does not issue or recover credentials")
            }
            _ => None,
        }
    }
}

/// `id=purpose`, `id=purpose@project`, or `id=purpose@project!` when revoked.
/// A bare id is not a grant. One purpose does not authorize the others.
fn issued_grants(raw: &str) -> Vec<IssuedGrant> {
    let mut grants = Vec::new();
    for item in raw.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (body, usable) = match item.strip_suffix('!') {
            Some(rest) => (rest, false),
            None => (item, true),
        };
        let Some((id, rest)) = body.split_once('=') else {
            continue;
        };
        let (purpose, project_id) = match rest.split_once('@') {
            Some((purpose, project)) => (purpose, project),
            None => (rest, ""),
        };
        let Some(purpose) = CredentialPurpose::parse(purpose) else {
            continue;
        };
        if !reference_id(id) || (!project_id.is_empty() && !reference_id(project_id)) {
            continue;
        }
        if grants.iter().any(|grant: &IssuedGrant| grant.id == id) {
            continue;
        }
        if grants.len() == 64 {
            break;
        }
        grants.push(IssuedGrant {
            id: id.to_string(),
            purpose,
            project_id: project_id.to_string(),
            usable,
        });
    }
    grants
}

fn reference_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// A setting whose value is fetched. Credential material must not be substituted
/// into it.
pub fn url_setting(key: &str) -> bool {
    let key = key.as_bytes();
    key.windows(3)
        .any(|window| window.eq_ignore_ascii_case(b"url"))
        || key.ends_with(b"_ADDR")
        || key.ends_with(b"_ADDRESS")
}

/// An opened credential may be fetched only when it is itself an absolute URL
/// and does not carry key material.
pub fn opened_url(secret: &str) -> bool {
    (secret.starts_with("https://")
        || secret.starts_with("http://")
        || secret.starts_with("wss://"))
        && !secret.contains("nsec1")
        && !secret.contains('\n')
        && !secret.contains('\u{1e}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> String + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_string())
                .unwrap_or_default()
        }
    }

    #[test]
    fn the_worker_filter_loads_hosted_instance_and_drops_an_unknown_name() {
        let present = |key: &str| match key {
            "HOSTED_INSTANCE" => Some("true".to_string()),
            "HOSTED_ISSUED_CREDENTIALS" => {
                Some("cred-sender-orders=sender@orders,MARMOT_STORAGE_KEY".to_string())
            }
            "WATCHDOG_REVISION" => Some("0123456789abcdef0123456789abcdef01234567".to_string()),
            "CHECK_CONCURRENCY" => Some("6".to_string()),
            "PRIVATE_NETWORK_PROFILE" => Some("true".to_string()),
            "WATCHDOG_RUNTIME" => Some("native".to_string()),
            "NOT_A_CONFIG_KEY" => Some("true".to_string()),
            _ => None,
        };
        let mut vars = retain_process_bindings(present);
        assert!(!vars.contains_key("NOT_A_CONFIG_KEY"));
        assert_eq!(
            vars.get("HOSTED_INSTANCE").map(String::as_str),
            Some("true")
        );
        stamp_runtime(&mut vars, Runtime::Cloudflare);
        let policy = RuntimePolicy::load(
            |key| vars.get(key).cloned().unwrap_or_default(),
            Runtime::Cloudflare,
        );
        assert!(policy.hosted);
        assert!(!policy.pins_dns);
        assert!(!policy.private_network);
        assert_eq!(policy.max_concurrency, LIMITS.max_concurrency);
        assert_eq!(policy.runtime, Runtime::Cloudflare);
        assert_eq!(policy.revision, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(
            policy.issued,
            vec![IssuedGrant {
                id: "cred-sender-orders".into(),
                purpose: CredentialPurpose::Sender,
                project_id: "orders".into(),
                usable: true,
            }]
        );
        assert_eq!(
            vars.get("WATCHDOG_RUNTIME").map(String::as_str),
            Some("cloudflare")
        );
    }

    #[test]
    fn a_trusted_process_keeps_its_own_private_network_and_concurrency() {
        let policy = RuntimePolicy::load(
            process(&[
                ("PRIVATE_NETWORK_PROFILE", "true"),
                ("CHECK_CONCURRENCY", "5"),
            ]),
            Runtime::Native,
        );
        assert!(!policy.hosted);
        assert!(policy.pins_dns);
        assert!(policy.private_network);
        assert_eq!(policy.max_concurrency, 5);
        assert!(policy.issued.is_empty());
    }
}
