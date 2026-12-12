//! Read-only judgments for a Lightning node and an Electrum server.
//! Neither starts a payment or broadcasts a transaction.

use serde_json::Value;

use crate::domain::{check_result, misconfigured, unknown_result, CheckResult, MonitorStatus};
use crate::url_policy::{assert_probe_address, UrlPolicyError};

/// `GET /v1/getinfo` only. A synced node is healthy. A node that answers and
/// is behind the chain is degraded. This does not look at invoices or payments.
pub fn judge_lightning(status: u16, body: &str) -> CheckResult {
    if matches!(status, 401 | 403) {
        let mut result = misconfigured(
            "The Lightning node rejected the read-only getinfo request.",
            None,
        );
        result.error_class = Some("unauthorized".to_string());
        return result;
    }
    if !(200..300).contains(&status) {
        return check_result(
            MonitorStatus::Down,
            Some("http_status"),
            "The Lightning node getinfo request failed.",
            None,
            None,
        );
    }
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return unknown_result(
            "The Lightning node getinfo response did not match the expected schema.",
            "schema",
            None,
        );
    };
    let Some(synced) = value.get("synced_to_chain").and_then(Value::as_bool) else {
        return unknown_result(
            "The Lightning node getinfo response did not match the expected schema.",
            "schema",
            None,
        );
    };
    if !pubkey_present(value.get("identity_pubkey").and_then(Value::as_str)) {
        return unknown_result(
            "The Lightning node getinfo response did not match the expected schema.",
            "schema",
            None,
        );
    }
    if synced {
        check_result(
            MonitorStatus::Healthy,
            None,
            "The Lightning node answered getinfo and is synced to the chain.",
            None,
            None,
        )
    } else {
        check_result(
            MonitorStatus::Degraded,
            Some("sync_lag"),
            "The Lightning node answered getinfo and is behind the chain.",
            None,
            None,
        )
    }
}

/// One `server.version` reply. A two-string result is healthy. A JSON-RPC
/// error is degraded. This does not treat any other method as success.
pub fn judge_electrum(line: &str) -> CheckResult {
    let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
        return unknown_result(
            "The Electrum server.version reply did not match the expected schema.",
            "schema",
            None,
        );
    };
    if value.get("error").is_some() && !value.get("error").is_some_and(Value::is_null) {
        return check_result(
            MonitorStatus::Degraded,
            Some("protocol"),
            "The Electrum server rejected the read-only version request.",
            None,
            None,
        );
    }
    let Some(result) = value.get("result").and_then(Value::as_array) else {
        return unknown_result(
            "The Electrum server.version reply did not match the expected schema.",
            "schema",
            None,
        );
    };
    let pair = result.len() == 2
        && result.iter().all(|item| {
            item.as_str()
                .is_some_and(|text| !text.is_empty() && text.len() <= 128)
        });
    if !pair {
        return unknown_result(
            "The Electrum server.version reply did not match the expected schema.",
            "schema",
            None,
        );
    }
    check_result(
        MonitorStatus::Healthy,
        None,
        "The Electrum server answered server.version.",
        None,
        None,
    )
}

/// Where a read-only Electrum `server.version` request is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElectrumTarget {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

/// Accepts `host:port`, `tcp://host:port`, or `ssl://host:port`. A path, a
/// credential, or any other scheme is rejected so the check cannot be aimed
/// at a broadcast URL.
pub fn parse_electrum_target(
    raw: &str,
    private_network: bool,
) -> Result<ElectrumTarget, UrlPolicyError> {
    const INVALID: UrlPolicyError = UrlPolicyError {
        message: "The Electrum address must be host:port, tcp://host:port, or ssl://host:port.",
    };
    let raw = raw.trim();
    let (tls, rest) = if let Some(rest) = raw.strip_prefix("ssl://") {
        (true, rest)
    } else if let Some(rest) = raw.strip_prefix("tcp://") {
        (false, rest)
    } else if raw.contains("://") {
        return Err(INVALID);
    } else {
        (false, raw)
    };
    if rest.contains('@') || rest.contains('/') || rest.contains('?') {
        return Err(INVALID);
    }
    let address = assert_probe_address(rest, None, private_network)?;
    Ok(ElectrumTarget {
        host: address.host,
        port: address.port,
        tls,
    })
}

fn pubkey_present(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return false;
    };
    matches!(value.len(), 64 | 66) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBKEY: &str = "02aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn lightning_getinfo_separates_a_synced_node_from_lag_and_a_bad_body() {
        let synced =
            format!(r#"{{"identity_pubkey":"{PUBKEY}","synced_to_chain":true,"alias":"hidden"}}"#);
        let healthy = judge_lightning(200, &synced);
        assert_eq!(healthy.status, MonitorStatus::Healthy);
        assert!(!healthy.summary.contains("hidden"));
        let behind = format!(r#"{{"identity_pubkey":"{PUBKEY}","synced_to_chain":false}}"#);
        let lag = judge_lightning(200, &behind);
        assert_eq!(
            (lag.status, lag.error_class.as_deref()),
            (MonitorStatus::Degraded, Some("sync_lag"))
        );
        assert_eq!(
            judge_lightning(401, "{}").error_class.as_deref(),
            Some("unauthorized")
        );
        assert_eq!(
            judge_lightning(200, r#"{"synced_to_chain":true}"#)
                .error_class
                .as_deref(),
            Some("schema")
        );
    }

    #[test]
    fn electrum_accepts_a_version_pair_and_rejects_anything_else() {
        let line = r#"{"jsonrpc":"2.0","result":["ElectrumX 1.16.0","1.4"],"id":1}"#;
        assert_eq!(judge_electrum(line).status, MonitorStatus::Healthy);
        let rejected = r#"{"jsonrpc":"2.0","error":{"code":1,"message":"no"},"id":1}"#;
        assert_eq!(
            judge_electrum(rejected).error_class.as_deref(),
            Some("protocol")
        );
        assert_eq!(
            judge_electrum(r#"{"result":"deadbeef"}"#)
                .error_class
                .as_deref(),
            Some("schema")
        );
    }

    #[test]
    fn an_electrum_target_cannot_carry_a_path_or_another_scheme() {
        let target = parse_electrum_target("ssl://electrum.example:50002", false).unwrap();
        assert!(target.tls);
        assert_eq!(target.port, 50002);
        assert!(
            !parse_electrum_target("tcp://electrum.example:50001", false)
                .unwrap()
                .tls
        );
        assert!(parse_electrum_target("electrum.example:50001/tx", false).is_err());
        assert!(parse_electrum_target("http://electrum.example:50001", false).is_err());
    }
}
