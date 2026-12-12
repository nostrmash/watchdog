use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarmotConversationMode {
    #[default]
    Direct,
    Group,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationConfig {
    pub mode: MarmotConversationMode,
    #[serde(default)]
    pub name: String,
}

impl ConversationConfig {
    pub fn from_env<'a>(
        project: &str,
        get: impl Fn(&str) -> Option<&'a str>,
    ) -> Result<Self, &'static str> {
        let project = project.to_ascii_uppercase().replace('-', "_");
        let parse_mode = |key: &str| match get(key).map(str::trim) {
            None => Ok(None),
            Some("direct") => Ok(Some(MarmotConversationMode::Direct)),
            Some("group") => Ok(Some(MarmotConversationMode::Group)),
            Some(_) => Err("invalid_marmot_conversation_mode"),
        };
        let global = parse_mode("MARMOT_CONVERSATION_MODE")?;
        let mode = parse_mode(&format!("MARMOT_{project}_CONVERSATION_MODE"))?
            .or(global)
            .unwrap_or_default();
        let name = match mode {
            MarmotConversationMode::Direct => String::new(),
            MarmotConversationMode::Group => get(&format!("MARMOT_{project}_GROUP_NAME"))
                .unwrap_or_default()
                .trim()
                .to_owned(),
        };
        let config = Self { mode, name };
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        // The pinned MDK GroupProfileV1 name limit is 256 UTF-8 bytes.
        match self.mode {
            MarmotConversationMode::Direct if self.name.is_empty() => Ok(()),
            MarmotConversationMode::Group
                if !self.name.is_empty()
                    && self.name == self.name.trim()
                    && self.name.len() <= 256
                    && !self.name.chars().any(char::is_control) =>
            {
                Ok(())
            }
            _ => Err("invalid_marmot_group_name"),
        }
    }
}

pub fn configured_recipient(
    raw_map: &str,
    admin: &str,
    project: &str,
) -> Result<String, &'static str> {
    if let Some(recipient) = crate::catalog::project_recipient(raw_map, admin, project) {
        return Ok(recipient);
    }
    let Ok(values) = serde_json::from_str::<serde_json::Value>(raw_map) else {
        return Err("recipient_unconfigured");
    };
    if values[project].is_array() {
        return Err("multiple_recipient_accounts_unsupported");
    }
    Err("recipient_unconfigured")
}

/// Recipients for one Marmot conversation.
///
/// Direct mode stays one account and does not start a group. Group mode uses
/// the same list NIP-17 already parsed, including one account. Duplicates
/// collapse. This does not change the NIP-17 recipient identity.
pub fn configured_marmot_accounts(
    raw_map: &str,
    admin: &str,
    project: &str,
    mode: MarmotConversationMode,
) -> Result<Vec<String>, &'static str> {
    let values = match crate::catalog::project_recipient_values(raw_map, admin, project) {
        Ok(values) => values,
        Err(crate::catalog::RecipientListError::Limit) => return Err("recipient_limit"),
        Err(_) => return Err("recipient_unconfigured"),
    };
    if mode != MarmotConversationMode::Group && values.len() > 1 {
        return Err("multiple_recipient_accounts_unsupported");
    }
    let mut accounts = Vec::new();
    for value in values {
        if accounts
            .iter()
            .any(|account: &String| account.eq_ignore_ascii_case(&value))
        {
            continue;
        }
        accounts.push(value);
    }
    if accounts.is_empty() {
        return Err("recipient_unconfigured");
    }
    Ok(accounts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(vars: &[(&str, &str)]) -> Result<ConversationConfig, &'static str> {
        ConversationConfig::from_env("smartflowsocial", |key| {
            vars.iter()
                .find_map(|(name, value)| (*name == key).then_some(*value))
        })
    }

    #[test]
    fn direct_by_default_even_with_a_group_name() {
        assert_eq!(config(&[]), Ok(ConversationConfig::default()));
        assert_eq!(
            config(&[("MARMOT_SMARTFLOWSOCIAL_GROUP_NAME", "Alerts")]),
            config(&[])
        );
        assert_eq!(
            config(&[("MARMOT_CONVERSATION_MODE", "direct")]),
            config(&[])
        );
    }

    #[test]
    fn project_mode_overrides_global_and_group_requires_a_name() {
        assert_eq!(
            config(&[
                ("MARMOT_CONVERSATION_MODE", "group"),
                ("MARMOT_SMARTFLOWSOCIAL_CONVERSATION_MODE", "direct")
            ]),
            config(&[])
        );
        assert_eq!(
            config(&[
                ("MARMOT_CONVERSATION_MODE", "direct"),
                ("MARMOT_SMARTFLOWSOCIAL_CONVERSATION_MODE", "group"),
                ("MARMOT_SMARTFLOWSOCIAL_GROUP_NAME", " Alerts ")
            ]),
            Ok(ConversationConfig {
                mode: MarmotConversationMode::Group,
                name: "Alerts".into()
            })
        );
        for name in ["", "  ", "Al\nerts", &"é".repeat(129)] {
            assert_eq!(
                config(&[
                    ("MARMOT_CONVERSATION_MODE", "group"),
                    ("MARMOT_SMARTFLOWSOCIAL_GROUP_NAME", name)
                ]),
                Err("invalid_marmot_group_name")
            );
        }
    }

    #[test]
    fn keeps_the_existing_single_recipient_mapping_and_rejects_arrays() {
        assert_eq!(
            configured_recipient("{}", "admin", "smartflowsocial"),
            Ok("admin".into())
        );
        assert_eq!(
            configured_recipient(r#"{"smartflowsocial":"peer"}"#, "admin", "smartflowsocial"),
            Ok("peer".into())
        );
        assert_eq!(
            configured_recipient(
                r#"{"smartflowsocial":["peer","extra"]}"#,
                "admin",
                "smartflowsocial"
            ),
            Err("multiple_recipient_accounts_unsupported")
        );
        let map = r#"{"smartflowsocial":["peer","extra","peer"]}"#;
        assert_eq!(
            configured_marmot_accounts(
                map,
                "admin",
                "smartflowsocial",
                MarmotConversationMode::Direct
            ),
            Err("multiple_recipient_accounts_unsupported")
        );
        assert_eq!(
            configured_marmot_accounts(
                map,
                "admin",
                "smartflowsocial",
                MarmotConversationMode::Group
            ),
            Ok(vec!["peer".into(), "extra".into()])
        );
        assert_eq!(
            configured_marmot_accounts(
                r#"{"smartflowsocial":"peer"}"#,
                "admin",
                "smartflowsocial",
                MarmotConversationMode::Direct
            ),
            Ok(vec!["peer".into()])
        );
    }

    #[test]
    fn invalid_configured_modes_fail_validation() {
        for mode in ["", "unknown"] {
            assert_eq!(
                config(&[("MARMOT_CONVERSATION_MODE", mode)]),
                Err("invalid_marmot_conversation_mode")
            );
            assert_eq!(
                config(&[("MARMOT_SMARTFLOWSOCIAL_CONVERSATION_MODE", mode)]),
                Err("invalid_marmot_conversation_mode")
            );
        }
    }
}
