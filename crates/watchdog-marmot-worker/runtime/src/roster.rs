//! Explicit-group roster transitions.
//!
//! An established direct conversation stays one recipient. An established
//! explicit group does not edit its MLS state in place. Addition and removal
//! open a second conversation for the new roster, and that conversation becomes
//! active only after its membership and device leaves match the whole roster
//! and a test message has been encrypted for that roster alone.
//!
//! Removing an account does not revoke a message that account already
//! decrypted. Ciphertext stays on the conversation that produced it.

use cgka_traits::{GroupId, KeyPackage, TransportMessage};
use mdk_do_storage::{AccountBinding, MembershipIntent, RosterTransition};
use watchdog_core::group_auth::{
    authorize_explicit_roster, authorize_roster_transition, pending_disposition,
    PendingDisposition, TransitionPhase,
};

use super::{hash_text, map_storage, Session, SessionError};

pub(super) struct Admission {
    pub roster: Vec<String>,
    pub generation: u64,
    pub devices: Vec<String>,
}

fn effective_generation(binding: &AccountBinding) -> u64 {
    if binding.membership_generation > 0 {
        binding.membership_generation
    } else if binding.group_id_hex.is_some() {
        1
    } else {
        0
    }
}

fn transition_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

pub fn welcome_id(id: &str) -> String {
    format!("roster-welcome:{id}")
}

pub fn test_id(id: &str) -> String {
    format!("roster-test:{id}")
}

fn device_rows(leaves: &[(String, u32)], roster: &[String]) -> Vec<String> {
    let mut rows = Vec::new();
    for (account, leaf) in leaves {
        if roster.iter().any(|id| id == account) {
            rows.push(format!("{account}:{leaf}"));
        }
    }
    rows.sort();
    rows
}

fn phase_for(binding: &AccountBinding, group_hex: &str) -> (TransitionPhase, bool) {
    let pending = binding.roster_transitions.values().any(|row| row.pending());
    let on_source = binding
        .roster_transitions
        .values()
        .any(|row| (row.pending() || row.committed) && row.source_group == group_hex);
    let phase = if pending {
        TransitionPhase::Pending
    } else if binding.roster_transitions.values().any(|row| row.committed) {
        TransitionPhase::Committed
    } else {
        TransitionPhase::None
    };
    (phase, on_source)
}

/// A conversation migration qualifies its candidate before cutover. That
/// candidate is not the active group yet, and it is not a roster change.
fn pending_migration_target(binding: &AccountBinding, group_hex: &str) -> bool {
    let Some(active) = binding.group_id_hex.as_deref() else {
        return false;
    };
    binding.migrations.values().any(|row| {
        row.pending()
            && row.source_group.eq_ignore_ascii_case(active)
            && row.target_group.eq_ignore_ascii_case(group_hex)
    })
}

impl Session {
    /// Records an alert on the active roster without encrypting it.
    pub fn intend_chat(
        &self,
        alert_id: &str,
        group_id: &GroupId,
        text: &str,
    ) -> Result<(), SessionError> {
        self.prepare_admission(alert_id, group_id, text).map(|_| ())
    }

    pub(super) fn prepare_admission(
        &self,
        alert_id: &str,
        group_id: &GroupId,
        text: &str,
    ) -> Result<Admission, SessionError> {
        let mut binding = self.binding()?;
        if binding.recipient_hex.len() != 64 {
            return Err(SessionError::RecipientAbsent);
        }
        let group_hex = hex::encode(group_id.as_slice());
        let payload = hex::encode(hash_text(text));
        let active = binding.group_id_hex.clone().unwrap_or_default();
        let (phase, on_source) = phase_for(&binding, &group_hex);
        let migration_target = phase != TransitionPhase::Pending
            && !on_source
            && pending_migration_target(&binding, &group_hex);
        if let Some(intent) = binding
            .membership_intents
            .iter()
            .find(|row| row.alert_id == alert_id)
            .cloned()
        {
            if intent.payload_sha256 != payload || intent.group_id_hex != group_hex {
                return Err(SessionError::OperationConflict {
                    operation_id: alert_id.to_owned(),
                });
            }
            if intent.withheld {
                return Err(SessionError::MembershipHeld);
            }
            if migration_target {
                return Ok(Admission {
                    roster: intent.roster,
                    generation: intent.generation,
                    devices: intent.devices,
                });
            }
            let disposition =
                pending_disposition(false, true, on_source, group_hex == active, phase);
            if disposition == PendingDisposition::Withhold {
                if let Some(row) = binding
                    .membership_intents
                    .iter_mut()
                    .find(|row| row.alert_id == alert_id)
                {
                    row.withheld = true;
                }
                self.storage
                    .set_binding(binding, false)
                    .map_err(map_storage)?;
                return Err(SessionError::MembershipHeld);
            }
            if disposition == PendingDisposition::Refuse {
                return Err(refusal(phase));
            }
            return Ok(Admission {
                roster: intent.roster,
                generation: intent.generation,
                devices: intent.devices,
            });
        }
        let disposition = pending_disposition(false, false, on_source, group_hex == active, phase);
        if disposition != PendingDisposition::Admit && !migration_target {
            return Err(refusal(phase));
        }
        let roster = super::authorized_recipient_hexes(&binding);
        let generation = effective_generation(&binding);
        let devices = device_rows(&self.active_leaves(group_id).unwrap_or_default(), &roster);
        binding.membership_intents.push(MembershipIntent {
            alert_id: alert_id.to_owned(),
            group_id_hex: group_hex,
            roster: roster.clone(),
            generation,
            payload_sha256: payload,
            devices: devices.clone(),
            withheld: false,
        });
        self.storage
            .set_binding(binding, false)
            .map_err(map_storage)?;
        Ok(Admission {
            roster,
            generation,
            devices,
        })
    }

    /// Resolve package discovery targets for a new transition. An existing
    /// preparation can retry without reading the relay directory again.
    pub fn roster_package_recipients(&self, operation: &str, roster: &[String]) -> Result<Vec<String>, SessionError> {
        if !transition_id_ok(operation) {
            return Err(SessionError::Roster("roster_transition_id_invalid"));
        }
        let target = watchdog_core::group_auth::canonical_roster(roster).map_err(SessionError::Roster)?;
        let binding = self.binding()?;
        if binding.roster_transitions.contains_key(operation) {
            Ok(Vec::new())
        } else {
            Ok(target)
        }
    }

    /// Opens a new explicit conversation for `roster` and leaves the current
    /// one, including its ciphertext, unchanged.
    pub async fn prepare_roster_transition(
        &self,
        operation_id: &str,
        name: &str,
        roster: &[String],
        packages: Vec<KeyPackage>,
        relays: Vec<String>,
    ) -> Result<(GroupId, Vec<TransportMessage>), SessionError> {
        self.prepare_roster_with_presence(operation_id, name, roster, packages, relays, |id| {
            self.storage.publication(id).map(|row| row.is_some()).map_err(map_storage)
        }).await
    }

    /// The caller authenticates publication presence independently of the
    /// preparation view available to the protocol transaction.
    pub async fn prepare_roster_with_presence(
        &self,
        operation_id: &str,
        name: &str,
        roster: &[String],
        packages: Vec<KeyPackage>,
        relays: Vec<String>,
        has_publication: impl Fn(&str) -> Result<bool, SessionError>,
    ) -> Result<(GroupId, Vec<TransportMessage>), SessionError> {
        self.prepare_roster_in_scope(operation_id, name, roster, packages, relays, has_publication, None).await
    }

    /// The scoped caller has validated the source profile against the same
    /// committed account revision before opening the provisional target.
    #[cfg(mdk_selected_queries)]
    pub async fn prepare_scoped_roster(
        &self, operation_id: &str, name: &str, roster: &[String], packages: Vec<KeyPackage>, relays: Vec<String>,
        has_publication: impl Fn(&str) -> Result<bool, SessionError>, target: &GroupId, source: &str, direct: bool,
    ) -> Result<(GroupId, Vec<TransportMessage>), SessionError> {
        self.prepare_roster_in_scope(operation_id, name, roster, packages, relays, has_publication, Some((target, source, direct))).await
    }

    async fn prepare_roster_in_scope(
        &self, operation_id: &str, name: &str, roster: &[String], packages: Vec<KeyPackage>, relays: Vec<String>,
        has_publication: impl Fn(&str) -> Result<bool, SessionError>, scoped: Option<(&GroupId, &str, bool)>,
    ) -> Result<(GroupId, Vec<TransportMessage>), SessionError> {
        if !transition_id_ok(operation_id) {
            return Err(SessionError::Roster("roster_transition_id_invalid"));
        }
        let binding = self.binding()?;
        let source_group = binding
            .group_id_hex
            .clone()
            .ok_or(SessionError::Roster("conversation_unavailable"))?;
        let direct = match scoped {
            Some((_, source, direct)) if source == source_group => direct,
            Some(_) => return Err(SessionError::Roster("active_conversation_changed")),
            None => {
                let source_id = group_from_hex(&source_group)?;
                let profile = self.conversation_profile(&source_id)?
                    .ok_or(SessionError::Roster("conversation_projection_unavailable"))?;
                profile.mode == super::MarmotConversationMode::Direct
            }
        };
        let source = super::authorized_recipient_hexes(&binding);
        let (_, target) =
            authorize_roster_transition(direct, &self.public_key_hex(), &source, roster)
                .map_err(SessionError::Roster)?;
        if let Some(existing) = binding.roster_transitions.get(operation_id) {
            if existing.cancelled {
                return Err(SessionError::Roster("roster_transition_cancelled"));
            }
            if existing.target_roster != target {
                return Err(SessionError::OperationConflict {
                    operation_id: operation_id.to_owned(),
                });
            }
            let stored = self
                .storage
                .publication(&welcome_id(operation_id))
                .map_err(map_storage)?
                .ok_or(SessionError::Roster("roster_transition_welcome_missing"))?;
            let welcomes = if stored.welcomes.is_empty() {
                vec![stored.message]
            } else {
                stored.welcomes
            };
            return Ok((stored.group_id, welcomes));
        }
        if binding.roster_transitions.values().any(|row| row.pending()) {
            return Err(SessionError::Roster("another_roster_transition_is_pending"));
        }
        if packages.len() != target.len() {
            return Err(SessionError::Roster("recipient_device_absent"));
        }
        let welcome = welcome_id(operation_id);
        let transition = format!("roster:{operation_id}");
        let migration = Some((transition.as_str(), source_group.as_str()));
        #[cfg(mdk_selected_queries)]
        let (group, welcomes) = if let Some((target, _, _)) = scoped {
            self.create_scoped_conversation(target, &welcome, name, packages, relays, migration).await?
        } else {
            self.create_conversation(&welcome, name, packages, relays, migration).await?
        };
        #[cfg(not(mdk_selected_queries))]
        let (group, welcomes) = self.create_conversation(&welcome, name, packages, relays, migration).await?;
        let mut binding = self.binding()?;
        for intent in &mut binding.membership_intents {
            if intent.group_id_hex == source_group && !has_publication(&intent.alert_id)? {
                intent.withheld = true;
            }
        }
        let generation_before = effective_generation(&binding);
        binding.roster_transitions.insert(
            operation_id.to_owned(),
            RosterTransition {
                source_group,
                target_group: hex::encode(group.as_slice()),
                source_roster: source,
                target_roster: target,
                generation_before,
                generation_after: generation_before.saturating_add(1),
                target_devices: Vec::new(),
                prepared_at_ms: super::clock::unix_ms(),
                committed: false,
                cancelled: false,
            },
        );
        self.storage
            .set_binding(binding, false)
            .map_err(map_storage)?;
        Ok((group, welcomes))
    }

    pub fn cancel_roster_transition(&self, operation_id: &str) -> Result<(), SessionError> {
        self.cancel_roster_with_presence(operation_id, |id| {
            self.storage.publication(id).map(|row| row.is_some()).map_err(map_storage)
        })
    }

    pub fn cancel_roster_with_presence(
        &self,
        operation_id: &str,
        has_publication: impl Fn(&str) -> Result<bool, SessionError>,
    ) -> Result<(), SessionError> {
        let mut binding = self.binding()?;
        let Some(saved) = binding.roster_transitions.get_mut(operation_id) else {
            return Err(SessionError::Roster("roster_transition_absent"));
        };
        if saved.committed {
            return Err(SessionError::Roster("roster_transition_committed"));
        }
        saved.cancelled = true;
        binding.reconcile_roster_routes();
        for intent in &mut binding.membership_intents {
            if intent.withheld && !has_publication(&intent.alert_id)? {
                intent.withheld = false;
            }
        }
        self.storage
            .set_binding(binding, false)
            .map_err(map_storage)?;
        Ok(())
    }

    /// Encrypts the qualification message for the target roster only.
    pub async fn send_roster_test(
        &self,
        operation_id: &str,
        text: &str,
    ) -> Result<TransportMessage, SessionError> {
        let binding = self.binding()?;
        let saved = binding
            .roster_transitions
            .get(operation_id)
            .filter(|row| row.pending())
            .cloned()
            .ok_or(SessionError::Roster("roster_transition_absent"))?;
        let devices = self.target_devices(&saved)?;
        let group = group_from_hex(&saved.target_group)?;
        let alert_id = test_id(operation_id);
        if let Some(existing) = self.storage.publication(&alert_id).map_err(map_storage)? {
            if existing.group_id != group || existing.authorized_recipients != saved.target_roster {
                return Err(SessionError::OperationConflict {
                    operation_id: alert_id,
                });
            }
            return Ok(existing.message);
        }
        let message = self
            .encrypt_chat(
                &alert_id,
                &group,
                text,
                hash_text(text),
                Admission {
                    roster: saved.target_roster.clone(),
                    generation: saved.generation_after,
                    devices: devices.clone(),
                },
            )
            .await?;
        let mut stored = self
            .storage
            .publication(&alert_id)
            .map_err(map_storage)?
            .ok_or(SessionError::Roster("roster_test_pending"))?;
        stored.authorized_recipients = saved.target_roster;
        stored.membership_generation = saved.generation_after;
        stored.device_authorization = devices;
        stored.recipient_hex = stored
            .authorized_recipients
            .first()
            .cloned()
            .unwrap_or_default();
        self.storage.put_publication(stored).map_err(map_storage)?;
        Ok(message.message)
    }

    /// Makes the qualified target the active conversation. The source group stays.
    pub fn commit_roster_transition(&self, operation_id: &str) -> Result<(), SessionError> {
        let mut binding = self.binding()?;
        let Some(mut saved) = binding.roster_transitions.get(operation_id).cloned() else {
            return Err(SessionError::Roster("roster_transition_absent"));
        };
        if saved.cancelled {
            return Err(SessionError::Roster("roster_transition_cancelled"));
        }
        if saved.committed {
            return Ok(());
        }
        if binding.group_id_hex.as_deref() != Some(saved.source_group.as_str()) {
            return Err(SessionError::Roster("active_conversation_changed"));
        }
        let devices = self.target_devices(&saved)?;
        let test = self
            .storage
            .publication(&test_id(operation_id))
            .map_err(map_storage)?
            .ok_or(SessionError::Roster("roster_test_pending"))?;
        let target = group_from_hex(&saved.target_group)?;
        if test.group_id != target || test.authorized_recipients != saved.target_roster {
            return Err(SessionError::Roster("roster_test_pending"));
        }
        saved.committed = true;
        saved.target_devices = devices;
        let generation = saved.generation_after;
        let recipient = saved
            .target_roster
            .first()
            .cloned()
            .ok_or(SessionError::Roster("membership_unknown"))?;
        let extras = saved.target_roster.iter().skip(1).cloned().collect();
        if let Some(migration) = binding.migrations.get(&format!("roster:{operation_id}")) {
            binding.nostr_group_hex = Some(migration.target_route.clone());
            binding.welcome_relays.clone_from(&migration.welcome_relays);
        }
        binding.group_id_hex = Some(saved.target_group.clone());
        binding.recipient_hex = recipient;
        binding.extra_recipients = extras;
        binding.membership_generation = generation;
        binding
            .roster_transitions
            .insert(operation_id.to_owned(), saved);
        binding.reconcile_roster_routes();
        self.storage
            .commit_membership(binding)
            .map_err(map_storage)?;
        Ok(())
    }

    fn target_devices(&self, saved: &RosterTransition) -> Result<Vec<String>, SessionError> {
        let group = group_from_hex(&saved.target_group)?;
        let members = self.member_ids(&group)?;
        let refs = saved
            .target_roster
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        authorize_explicit_roster(&members, &self.public_key_hex(), &refs)
            .map_err(SessionError::Roster)?;
        let devices = device_rows(&self.active_leaves(&group)?, &saved.target_roster);
        if saved.target_roster.iter().any(|account| {
            !devices
                .iter()
                .any(|row| row.starts_with(&format!("{account}:")))
        }) {
            return Err(SessionError::Roster("recipient_device_absent"));
        }
        Ok(devices)
    }
}

fn refusal(phase: TransitionPhase) -> SessionError {
    if phase == TransitionPhase::Committed {
        SessionError::RemovedAccount
    } else {
        SessionError::TransitionPending
    }
}

fn group_from_hex(value: &str) -> Result<GroupId, SessionError> {
    let bytes = hex::decode(value).map_err(|_| SessionError::Roster("group_id_invalid"))?;
    if bytes.is_empty() {
        return Err(SessionError::Roster("group_id_invalid"));
    }
    Ok(GroupId::new(bytes))
}
