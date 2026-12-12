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
/// to match the accounts this attempt names, in any order.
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
}
