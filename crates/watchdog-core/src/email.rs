//! Optional email. The mailbox list and the submission token stay in
//! configuration. The outbox stores the alert text, and a delivery error
//! never repeats an address or the token.

use serde_json::{json, Value};

use crate::url_policy::{assert_probe_url, UrlPolicy};
use crate::webhook::WebhookRequest;

/// A project may name at most this many mailboxes. A longer list configures
/// nothing, so a recipient is never dropped silently.
pub const EMAIL_RECIPIENT_LIMIT: usize = 8;

/// The sender mailbox, or `None` when it is empty or not a plain address.
pub fn email_from(raw: &str) -> Option<String> {
    mailbox(raw)
}

/// The project's mailboxes. One string or an array of at most
/// [`EMAIL_RECIPIENT_LIMIT`] addresses. Duplicates are removed. An invalid
/// entry rejects the whole list.
pub fn email_recipients(raw: &str, project_id: &str) -> Option<Vec<String>> {
    if raw.trim().is_empty() {
        return None;
    }
    let parsed: Value = serde_json::from_str(raw).ok()?;
    let entry = parsed.as_object()?.get(project_id)?;
    let values: Vec<&str> = match entry {
        Value::String(one) => vec![one.as_str()],
        Value::Array(items) => {
            if items.is_empty() || items.len() > EMAIL_RECIPIENT_LIMIT {
                return None;
            }
            items
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()?
        }
        _ => return None,
    };
    let mut recipients = Vec::new();
    for value in values {
        let address = mailbox(value)?;
        if recipients
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&address))
        {
            continue;
        }
        recipients.push(address);
    }
    if recipients.is_empty() {
        None
    } else {
        Some(recipients)
    }
}

/// A bearer token for the submission endpoint. Whitespace, control
/// characters, and a value longer than 256 characters are ignored.
pub fn email_token(raw: &str) -> Option<String> {
    let token = raw.trim();
    if token.is_empty()
        || token.len() > 256
        || token
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return None;
    }
    Some(token.to_string())
}

fn allows_private(get: &impl Fn(&str) -> String) -> bool {
    get("PRIVATE_NETWORK_PROFILE") == "true"
}

/// The submission URL when it passes the same policy as a probe URL.
pub fn email_submit_url(raw: &str, private_network: bool) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let host = url::Url::parse(raw).ok()?.host_str()?.to_string();
    let url = assert_probe_url(
        raw,
        UrlPolicy {
            allow_hosts: &[host.as_str()],
            private_network,
        },
    )
    .ok()?;
    Some(url.to_string())
}

/// Which submission contract a project uses. Unset stays the generic JSON
/// body. `resend` is [Resend's send-email API](https://resend.com/docs/api-reference/emails/send-email).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmailProvider {
    Generic,
    Resend,
}

/// `EMAIL_PROVIDER`. An empty value is the generic contract. A name this
/// binary does not implement configures nothing.
pub fn email_provider(raw: &str) -> Option<EmailProvider> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "generic" => Some(EmailProvider::Generic),
        "resend" => Some(EmailProvider::Resend),
        _ => None,
    }
}

/// Resend accepts `POST https://api.resend.com/emails` and nothing else here.
pub const RESEND_SUBMIT_URL: &str = "https://api.resend.com/emails";

fn resend_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    parsed.scheme() == "https"
        && parsed.host_str() == Some("api.resend.com")
        && parsed.port().is_none()
        && parsed.path() == "/emails"
        && parsed.query().is_none()
        && parsed.fragment().is_none()
}

/// Whether this project can be sent mail: a sender, a submission URL, and at
/// least one mailbox. Resend also requires its API token and its own URL.
pub fn email_configured(get: &impl Fn(&str) -> String, project_id: &str) -> bool {
    let Some(provider) = email_provider(&get("EMAIL_PROVIDER")) else {
        return false;
    };
    let Some(url) = email_submit_url(&get("EMAIL_SUBMIT_URL"), allows_private(get)) else {
        return false;
    };
    if provider == EmailProvider::Resend
        && (!resend_url(&url) || token_for(get, project_id).is_none())
    {
        return false;
    }
    email_from(&get("EMAIL_FROM")).is_some()
        && email_recipients(&get("EMAIL_RECIPIENTS"), project_id).is_some()
}

/// The alert a submission carries. Recipients are not part of it.
pub struct EmailMessage<'a> {
    pub id: &'a str,
    pub text: &'a str,
}

fn token_for(get: &impl Fn(&str) -> String, project_id: &str) -> Option<String> {
    let upper = project_id.to_ascii_uppercase().replace('-', "_");
    let specific = get(&format!("EMAIL_SUBMIT_TOKEN_{upper}"));
    let token_raw = if specific.is_empty() {
        get("EMAIL_SUBMIT_TOKEN")
    } else {
        specific
    };
    email_token(&token_raw)
}

/// The JSON submission for one alert. The token, when set, is an
/// `Authorization` header and is not written into the body.
///
/// The generic body is `id`, `from`, `to`, `subject`, and `text`, and any
/// 2xx answer is acceptance of that HTTP call. `EMAIL_PROVIDER=resend` posts
/// Resend's documented body (`from`, `to`, `subject`, `text`) to
/// [`RESEND_SUBMIT_URL`] with the alert id in `Idempotency-Key`. Acceptance
/// is Resend's HTTP 200 with a non-empty `id`. That id means Resend accepted
/// the API call. It does not mean the mailbox received the message.
pub fn email_request(
    get: &impl Fn(&str) -> String,
    project_id: &str,
    message: &EmailMessage<'_>,
) -> Result<WebhookRequest, &'static str> {
    let provider = email_provider(&get("EMAIL_PROVIDER")).ok_or("email_unavailable")?;
    let from = email_from(&get("EMAIL_FROM")).ok_or("email_unavailable")?;
    let to = email_recipients(&get("EMAIL_RECIPIENTS"), project_id).ok_or("email_unavailable")?;
    let url = email_submit_url(&get("EMAIL_SUBMIT_URL"), allows_private(get))
        .ok_or("email_unavailable")?;
    let subject = subject_line(message.text);
    let text = bounded(message.text, 4096);
    let mut headers = vec![
        ("content-type", "application/json".to_string()),
        ("user-agent", "nostr-watchdog".to_string()),
    ];
    let body = match provider {
        EmailProvider::Generic => {
            headers.push(("x-watchdog-delivery", message.id.to_string()));
            json!({
                "id": message.id,
                "from": from,
                "to": to,
                "subject": subject,
                "text": text,
            })
        }
        EmailProvider::Resend => {
            if !resend_url(&url) {
                return Err("email_unavailable");
            }
            let key = idempotency_key(message.id)?;
            headers.push(("idempotency-key", key.to_string()));
            json!({
                "from": from,
                "to": to,
                "subject": subject,
                "text": text,
            })
        }
    };
    if let Some(token) = token_for(get, project_id) {
        headers.push(("authorization", format!("Bearer {token}")));
    } else if provider == EmailProvider::Resend {
        return Err("email_unavailable");
    }
    Ok(WebhookRequest {
        url,
        headers,
        body: body.to_string(),
    })
}

fn idempotency_key(id: &str) -> Result<&str, &'static str> {
    if (1..=256).contains(&id.len()) && !id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        Ok(id)
    } else {
        Err("email_unavailable")
    }
}

/// Whether this answer is provider acceptance. Generic acceptance is any
/// 2xx. Resend acceptance is HTTP 200 and a JSON `id`. A 200 without that
/// id, including an empty body, is not acceptance. Neither result is mailbox
/// delivery.
pub fn submission_accepted(provider: EmailProvider, status: u16, body: &[u8]) -> bool {
    match provider {
        EmailProvider::Generic => (200..300).contains(&status),
        EmailProvider::Resend => resend_email_id(status, body).is_some(),
    }
}

fn resend_email_id(status: u16, body: &[u8]) -> Option<String> {
    if status != 200 {
        return None;
    }
    let value: Value = serde_json::from_slice(body).ok()?;
    let id = value.get("id")?.as_str()?;
    if id.is_empty() || id.len() > 256 || id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return None;
    }
    Some(id.to_string())
}

/// A single mailbox: `local@domain`, with no display name.
fn mailbox(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !(3..=254).contains(&raw.len()) || raw.chars().any(char::is_control) {
        return None;
    }
    let (local, domain) = raw.split_once('@')?;
    if local.is_empty()
        || local.len() > 64
        || domain.is_empty()
        || domain.len() > 253
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
    {
        return None;
    }
    if !local
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '%' | '+' | '-'))
    {
        return None;
    }
    if !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
    {
        return None;
    }
    let domain_ok = domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    });
    if !domain_ok {
        return None;
    }
    Some(format!("{local}@{}", domain.to_ascii_lowercase()))
}

fn subject_line(text: &str) -> String {
    let line: String = text
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|ch| !ch.is_control())
        .take(200)
        .collect();
    let line = line.trim();
    if line.is_empty() {
        "Watchdog alert".to_string()
    } else {
        line.to_string()
    }
}

fn bounded(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut shortened: String = text.chars().take(limit.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "email-submit-token-not-in-the-body";

    fn vars(key: &str) -> String {
        match key {
            "EMAIL_FROM" => "watchdog@example.com".to_string(),
            "EMAIL_RECIPIENTS" => {
                r#"{"orders": ["ops@example.com", "ops@example.com", "Ops@Example.com", "oncall@example.com"]}"#
                    .to_string()
            }
            "EMAIL_SUBMIT_URL" => "https://mail.example/submit".to_string(),
            "EMAIL_SUBMIT_TOKEN" => TOKEN.to_string(),
            _ => String::new(),
        }
    }

    #[test]
    fn a_project_list_is_deduped_and_a_bad_list_configures_nothing() {
        let recipients = email_recipients(&vars("EMAIL_RECIPIENTS"), "orders").unwrap();
        assert_eq!(
            recipients,
            vec![
                "ops@example.com".to_string(),
                "oncall@example.com".to_string()
            ]
        );
        assert!(email_recipients(&vars("EMAIL_RECIPIENTS"), "missing").is_none());
        assert!(email_recipients(r#"{"orders": "Ops <ops@example.com>"}"#, "orders").is_none());
        assert!(email_recipients(
            r#"{"orders": ["one@example.com", "two@example.com", "three@example.com", "four@example.com", "five@example.com", "six@example.com", "seven@example.com", "eight@example.com", "nine@example.com"]}"#,
            "orders"
        )
        .is_none());
        assert_eq!(
            email_recipients(r#"{"orders": "ops@example.com"}"#, "orders").as_deref(),
            Some(["ops@example.com".to_string()].as_slice())
        );
        assert!(email_from("not an address").is_none());
        assert!(email_token("has a space").is_none());
    }

    #[test]
    fn the_submission_url_follows_the_probe_policy() {
        assert_eq!(
            email_submit_url("https://mail.example/submit", false).as_deref(),
            Some("https://mail.example/submit")
        );
        assert!(email_submit_url("http://mail.example/submit", false).is_none());
        assert!(email_submit_url("https://user:secret@mail.example/submit", false).is_none());
        assert!(email_submit_url("http://127.0.0.1:8787/submit", false).is_none());
        assert!(email_submit_url("http://127.0.0.1:8787/submit", true).is_some());
    }

    #[test]
    fn the_request_carries_the_token_as_a_header_and_not_in_the_body() {
        let request = email_request(
            &vars,
            "orders",
            &EmailMessage {
                id: "alt_1",
                text: "Orders API readiness is down\nThe check failed.",
            },
        )
        .unwrap();

        assert_eq!(request.url, "https://mail.example/submit");
        assert!(request
            .headers
            .iter()
            .any(|(name, value)| *name == "authorization" && value == &format!("Bearer {TOKEN}")));
        assert!(!request.body.contains(TOKEN));
        assert!(request.body.contains("ops@example.com"));
        assert!(request.body.contains("oncall@example.com"));
        let parsed: Value = serde_json::from_str(&request.body).unwrap();
        assert_eq!(parsed["subject"], "Orders API readiness is down");
        assert_eq!(parsed["id"], "alt_1");
        assert!(email_configured(&vars, "orders"));
        assert!(!email_configured(&vars, "missing"));
    }

    fn resend_vars(key: &str) -> String {
        match key {
            "EMAIL_PROVIDER" => "resend".to_string(),
            "EMAIL_SUBMIT_URL" => RESEND_SUBMIT_URL.to_string(),
            _ => vars(key),
        }
    }

    #[test]
    fn resend_posts_its_documented_body_and_accepts_only_an_email_id() {
        let request = email_request(
            &resend_vars,
            "orders",
            &EmailMessage {
                id: "alt_1",
                text: "Orders API readiness is down\nThe check failed.",
            },
        )
        .unwrap();
        assert_eq!(request.url, RESEND_SUBMIT_URL);
        assert!(request
            .headers
            .iter()
            .any(|(name, value)| *name == "idempotency-key" && value == "alt_1"));
        assert!(request
            .headers
            .iter()
            .any(|(name, value)| *name == "authorization" && value == &format!("Bearer {TOKEN}")));
        assert!(!request.body.contains(TOKEN));
        assert!(!request.body.contains("alt_1"));
        let parsed: Value = serde_json::from_str(&request.body).unwrap();
        let keys: Vec<_> = parsed.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["from", "subject", "text", "to"]);
        assert_eq!(parsed["from"], "watchdog@example.com");
        assert_eq!(
            parsed["to"],
            json!(["ops@example.com", "oncall@example.com"])
        );
        assert_eq!(parsed["subject"], "Orders API readiness is down");
        assert!(submission_accepted(
            EmailProvider::Resend,
            200,
            br#"{"id":"49a3999c-0ce1-4ea6-ab68-afcd6dc2e794"}"#
        ));
        assert!(!submission_accepted(EmailProvider::Resend, 200, b"{}"));
        assert!(!submission_accepted(EmailProvider::Resend, 200, b""));
        assert!(!submission_accepted(
            EmailProvider::Resend,
            202,
            br#"{"id":"49a3999c-0ce1-4ea6-ab68-afcd6dc2e794"}"#
        ));
        assert!(!submission_accepted(EmailProvider::Resend, 429, b"{}"));
        assert!(submission_accepted(EmailProvider::Generic, 202, b""));
        assert!(email_configured(&resend_vars, "orders"));
        let elsewhere = |key: &str| {
            if key == "EMAIL_SUBMIT_URL" {
                "https://mail.example/submit".to_string()
            } else {
                resend_vars(key)
            }
        };
        assert!(!email_configured(&elsewhere, "orders"));
        assert!(email_request(
            &elsewhere,
            "orders",
            &EmailMessage {
                id: "alt_1",
                text: "down",
            },
        )
        .is_err());
        let unnamed = |key: &str| {
            if key == "EMAIL_PROVIDER" {
                "postmark".to_string()
            } else {
                vars(key)
            }
        };
        assert!(!email_configured(&unnamed, "orders"));
    }
}
