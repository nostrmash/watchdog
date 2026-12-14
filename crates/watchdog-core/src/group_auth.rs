//! Account-level Marmot membership gate.
//!
//! MDK reports one record per account, including when that account has several
//! MLS leaves. A sender-only group must not pass. An account outside the
//! configured roster must not pass. Extra leaves of an allowed account stay
//! allowed. A direct conversation names one recipient. An explicit group names
//! every recipient. A passing result is the roster observed at this call. It
//! is not a lock held across MDK's later encryption. The next call can refuse
//! a recipient the previous call allowed.

pub fn authorize_group_members(
    members: &[String],
    sender: &str,
    recipient: &str,
) -> Result<(), &'static str> {
    authorize_explicit_roster(members, sender, &[recipient])
}

/// The observed accounts must be the sender plus exactly `recipients`.
pub fn authorize_explicit_roster(
    members: &[String],
    sender: &str,
    recipients: &[&str],
) -> Result<(), &'static str> {
    let sender = sender.trim().to_ascii_lowercase();
    if sender.is_empty() || recipients.is_empty() {
        return Err("membership_unknown");
    }
    let mut allowed = Vec::with_capacity(recipients.len());
    for recipient in recipients {
        let recipient = recipient.trim().to_ascii_lowercase();
        if recipient.is_empty() {
            return Err("membership_unknown");
        }
        if recipient == sender || allowed.iter().any(|item| item == &recipient) {
            return Err("membership_rejected");
        }
        allowed.push(recipient);
    }
    let members: Vec<String> = members
        .iter()
        .map(|member| member.trim().to_ascii_lowercase())
        .filter(|member| !member.is_empty())
        .collect();
    if members.is_empty() {
        return Err("membership_unknown");
    }
    if !members.iter().any(|member| member == &sender) {
        return Err("sender_absent");
    }
    if allowed
        .iter()
        .any(|recipient| !members.iter().any(|member| member == recipient))
    {
        return Err("recipient_absent");
    }
    if members
        .iter()
        .any(|member| member != &sender && !allowed.iter().any(|recipient| recipient == member))
    {
        return Err("membership_rejected");
    }
    Ok(())
}

/// A stored operation without a roster is one recipient. A stored roster has
/// to match the accounts this attempt names, in any order. The first stored
/// account is not a stand-in for the rest of the roster.
pub fn stored_roster_matches(stored: Option<&[String]>, current: &[String]) -> bool {
    let Some(stored) = stored else {
        return current.len() == 1;
    };
    let mut left: Vec<String> = stored
        .iter()
        .map(|item| item.to_ascii_lowercase())
        .collect();
    let mut right: Vec<String> = current
        .iter()
        .map(|item| item.to_ascii_lowercase())
        .collect();
    left.sort();
    right.sort();
    !left.is_empty() && left == right
}

/// Recipient accounts in lexicographic order. Duplicate and empty accounts are
/// rejected. This is the whole roster: index zero is not a separate identity.
pub fn canonical_roster(recipients: &[String]) -> Result<Vec<String>, &'static str> {
    if recipients.is_empty() || recipients.len() > 8 {
        return Err(if recipients.is_empty() {
            "membership_unknown"
        } else {
            "recipient_limit"
        });
    }
    let mut roster = Vec::with_capacity(recipients.len());
    for recipient in recipients {
        let recipient = recipient.trim().to_ascii_lowercase();
        if recipient.len() != 64
            || !recipient
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        {
            return Err("membership_unknown");
        }
        if roster.iter().any(|item| item == &recipient) {
            return Err("membership_rejected");
        }
        roster.push(recipient);
    }
    roster.sort();
    Ok(roster)
}

/// An explicit group may move to a different non-empty roster. A direct
/// conversation may not. The same set is not a transition.
pub fn authorize_roster_transition(
    direct: bool,
    sender: &str,
    source: &[String],
    target: &[String],
) -> Result<(Vec<String>, Vec<String>), &'static str> {
    let sender = sender.trim().to_ascii_lowercase();
    let source = canonical_roster(source)?;
    let target = canonical_roster(target)?;
    if source.iter().any(|id| id == &sender) || target.iter().any(|id| id == &sender) {
        return Err("membership_rejected");
    }
    if source == target {
        return Err("roster_unchanged");
    }
    if direct {
        return Err("direct_conversation_roster_fixed");
    }
    Ok((source, target))
}

/// A row that never stored a roster authorizes only its one recipient field.
/// That field is not the first account of a later, larger list.
pub fn historical_roster(
    stored: Option<&[String]>,
    primary: &str,
) -> Result<Vec<String>, &'static str> {
    match stored {
        Some(roster) => canonical_roster(roster),
        None => canonical_roster(&[primary.to_string()]),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationIdentity {
    pub sender: String,
    pub conversation: String,
    pub roster: Vec<String>,
    pub generation: u64,
    pub devices: Vec<String>,
}

/// Sender, conversation, generation, and the full roster have to match.
/// Device records may name only accounts in that roster. A newer leaf of an
/// account that was already authorized does not retarget the operation.
pub fn operation_identity_matches(stored: &OperationIdentity, attempt: &OperationIdentity) -> bool {
    if stored.generation == 0
        || attempt.generation == 0
        || stored.generation != attempt.generation
        || !stored.sender.eq_ignore_ascii_case(&attempt.sender)
        || !stored
            .conversation
            .eq_ignore_ascii_case(&attempt.conversation)
        || !stored_roster_matches(Some(&stored.roster), &attempt.roster)
    {
        return false;
    }
    devices_inside_roster(&stored.devices, &stored.roster)
        && devices_inside_roster(&attempt.devices, &stored.roster)
}

fn devices_inside_roster(devices: &[String], roster: &[String]) -> bool {
    devices.iter().all(|device| {
        let Some((account, leaf)) = device.split_once(':') else {
            return false;
        };
        !leaf.is_empty()
            && leaf.chars().all(|character| character.is_ascii_digit())
            && roster.iter().any(|id| id.eq_ignore_ascii_case(account))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionPhase {
    None,
    Pending,
    Committed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingDisposition {
    /// The ciphertext already exists and stays on its conversation.
    Replay,
    /// Recorded, not encrypted. Do not encrypt it for a later roster.
    Withhold,
    /// Do not start a new publication for this conversation.
    Refuse,
    /// Encrypt for the active roster and generation.
    Admit,
}

/// Pending operations keep the roster they were recorded with.
///
/// An encrypted operation is replayed and is not copied onto a conversation
/// that adds an account. An operation that was only recorded is withheld, so
/// it is not encrypted for the added account and is not published as a new
/// alert to an account the transition removes. Removal does not revoke a
/// message that account already decrypted: replay does not delete ciphertext.
pub fn pending_disposition(
    admitted: bool,
    recorded: bool,
    on_source: bool,
    on_active: bool,
    phase: TransitionPhase,
) -> PendingDisposition {
    if admitted {
        return PendingDisposition::Replay;
    }
    match phase {
        TransitionPhase::Pending => {
            if recorded {
                PendingDisposition::Withhold
            } else {
                PendingDisposition::Refuse
            }
        }
        TransitionPhase::Committed if on_source => {
            if recorded {
                PendingDisposition::Withhold
            } else {
                PendingDisposition::Refuse
            }
        }
        TransitionPhase::None if on_active => PendingDisposition::Admit,
        TransitionPhase::Committed if on_active && !on_source => PendingDisposition::Admit,
        _ => PendingDisposition::Refuse,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sender_only_group_is_rejected_and_both_parties_are_required() {
        let sender = "aa".repeat(32);
        let recipient = "bb".repeat(32);
        let other = "cc".repeat(32);
        let sender_only = vec![sender.clone()];
        let recipient_only = vec![recipient.clone()];
        let intruder = vec![sender.clone(), recipient.clone(), other];
        let extra_leaf = vec![sender.clone(), sender.clone(), recipient.clone()];
        assert_eq!(
            authorize_group_members(&sender_only, &sender, &recipient),
            Err("recipient_absent")
        );
        assert_eq!(
            authorize_group_members(&recipient_only, &sender, &recipient),
            Err("sender_absent")
        );
        assert_eq!(
            authorize_group_members(&intruder, &sender, &recipient),
            Err("membership_rejected")
        );
        assert_eq!(
            authorize_group_members(&extra_leaf, &sender, &recipient),
            Ok(())
        );
    }

    #[test]
    fn a_later_roster_that_removes_the_recipient_does_not_keep_the_earlier_allowance() {
        let sender = "aa".repeat(32);
        let recipient = "bb".repeat(32);
        let present = vec![sender.clone(), recipient.clone()];
        let removed = vec![sender.clone()];
        let empty = Vec::<String>::new();
        assert_eq!(
            authorize_group_members(&present, &sender, &recipient),
            Ok(())
        );
        assert_eq!(
            authorize_group_members(&removed, &sender, &recipient),
            Err("recipient_absent")
        );
        assert_eq!(
            authorize_group_members(&empty, &sender, &recipient),
            Err("membership_unknown")
        );
    }

    #[test]
    fn an_explicit_group_allows_only_its_named_accounts() {
        let sender = "aa".repeat(32);
        let first = "bb".repeat(32);
        let second = "cc".repeat(32);
        let outsider = "dd".repeat(32);
        let roster = vec![sender.clone(), first.clone(), second.clone(), first.clone()];
        assert_eq!(
            authorize_explicit_roster(&roster, &sender, &[&first, &second]),
            Ok(())
        );
        assert_eq!(
            authorize_explicit_roster(&roster, &sender, &[&first]),
            Err("membership_rejected")
        );
        assert_eq!(
            authorize_group_members(&roster, &sender, &first),
            Err("membership_rejected")
        );
        let missing = vec![sender.clone(), first.clone()];
        assert_eq!(
            authorize_explicit_roster(&missing, &sender, &[&first, &second]),
            Err("recipient_absent")
        );
        let intruder = vec![sender.clone(), first.clone(), second.clone(), outsider];
        assert_eq!(
            authorize_explicit_roster(&intruder, &sender, &[&first, &second]),
            Err("membership_rejected")
        );
        let stored = vec![second.clone(), first.clone()];
        let current = vec![first, second];
        assert!(stored_roster_matches(Some(stored.as_slice()), &current));
        assert!(!stored_roster_matches(None, &current));
        assert!(stored_roster_matches(
            None,
            std::slice::from_ref(&current[0])
        ));
    }

    #[test]
    fn the_first_recipient_is_not_the_roster_and_a_direct_chat_does_not_change() {
        let sender = "aa".repeat(32);
        let first = "bb".repeat(32);
        let second = "cc".repeat(32);
        let third = "dd".repeat(32);
        let source = vec![first.clone(), second.clone()];
        let added = vec![second.clone(), first.clone(), third.clone()];
        let (from, to) = authorize_roster_transition(false, &sender, &source, &added).unwrap();
        assert_eq!(from, vec![first.clone(), second.clone()]);
        assert_eq!(to, vec![first.clone(), second.clone(), third.clone()]);
        assert_ne!(to[0], third);
        assert_eq!(
            authorize_roster_transition(true, &sender, &source, &added),
            Err("direct_conversation_roster_fixed")
        );
        assert_eq!(
            historical_roster(None, &first).unwrap(),
            vec![first.clone()]
        );
        assert!(historical_roster(None, &first).unwrap() != source);
        let identity = OperationIdentity {
            sender: sender.clone(),
            conversation: "group".into(),
            roster: from.clone(),
            generation: 1,
            devices: vec![format!("{first}:1"), format!("{second}:2")],
        };
        let mut reordered = identity.clone();
        reordered.roster = vec![second.clone(), first.clone()];
        reordered.devices = vec![format!("{first}:9")];
        assert!(operation_identity_matches(&identity, &reordered));
        let mut widened = identity.clone();
        widened.roster = to;
        assert!(!operation_identity_matches(&identity, &widened));
        let mut outsider = identity.clone();
        outsider.devices.push(format!("{third}:1"));
        assert!(!operation_identity_matches(&identity, &outsider));
        assert_eq!(
            pending_disposition(true, true, true, false, TransitionPhase::Committed),
            PendingDisposition::Replay
        );
        assert_eq!(
            pending_disposition(false, true, true, false, TransitionPhase::Pending),
            PendingDisposition::Withhold
        );
        assert_eq!(
            pending_disposition(false, false, true, false, TransitionPhase::Committed),
            PendingDisposition::Refuse
        );
        assert_eq!(
            pending_disposition(false, false, false, true, TransitionPhase::Committed),
            PendingDisposition::Admit
        );
        assert_eq!(
            pending_disposition(false, true, false, true, TransitionPhase::None),
            PendingDisposition::Admit
        );
    }
}
