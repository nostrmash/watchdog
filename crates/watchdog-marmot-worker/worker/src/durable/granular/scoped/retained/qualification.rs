//! Bounded synthetic inputs for the explicitly patched local test bundle.
use super::{Map, Result, Session, Value};
use cgka_traits::message::{MessageRecord, MessageState, StoredMessagePayload};
use cgka_traits::storage::MessageStorage;
use cgka_traits::{EpochId, GroupId, MessageId, TransportMessage};

// Preserve genuine signed bytes and model only the legacy disposition.
pub(super) fn mark_legacy_refusal(session: &Session, group: &GroupId, id: &MessageId) -> Result<()> {
    use cgka_traits::storage::GroupStorage;
    let storage = session.storage();
    let row = storage.get_message(id).map_err(|error| error.to_string())?;
    if !storage.get_group(group).is_ok_and(|group| group.removed) || &row.group_id != group
        || row.state != MessageState::Retryable || !StoredMessagePayload::decode(&row.payload)
            .is_ok_and(|payload| payload.as_raw_transport().is_some())
    {
        return Err("legacy refusal requires a native retryable input in a removed copy".into());
    }
    storage.update_message_state(id, MessageState::Failed).map_err(|error| error.to_string())
}

pub(super) fn require_empty_selector(session: &Session, group: &GroupId, epoch: EpochId) -> Result<()> {
    let rows = session.storage().list_messages_in_states_at_epoch(group, &[MessageState::Sent], epoch)
        .map_err(|error| error.to_string())?;
    if !rows.is_empty() {
        return Err("fixture selector was expected to prove absence".into());
    }
    Ok(())
}

pub(super) fn set_deferred_fixture(session: &Session, group: &GroupId, input: &Map<String, Value>) -> Result<()> {
    let count = input.get("count").and_then(Value::as_u64).filter(|count| (1..=16).contains(count))
        .ok_or("fixture deferred count required")?;
    let storage = session.storage();
    for index in 0..count {
        let id = fixture_id(0x9c, index);
        if input.get("retire").and_then(Value::as_bool) == Some(true) {
            storage.update_message_state(&id, MessageState::Failed).map_err(|error| error.to_string())?;
        } else {
            storage.put_message(&MessageRecord {
                id, group_id: group.clone(), epoch: EpochId(0), state: MessageState::PeelDeferred,
                payload: vec![0; 257 + index as usize], deferred_peel: None,
            }).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

pub(super) fn deferred_usage(session: &Session, group: &GroupId) -> Result<(usize, usize)> {
    session.storage().scoped_group_startup(&GroupId::new(Vec::new()))
        .readonly_deferred_message_usage(group).map_err(|error| error.to_string())?
        .ok_or_else(|| "fixture requires a read-only deferred group".into())
}

fn fixture_id(domain: u8, number: u64) -> MessageId {
    let mut bytes = [domain; 32];
    bytes[..8].copy_from_slice(&number.to_be_bytes());
    MessageId::new(bytes)
}

pub(super) fn stage(
    session: &Session,
    group: &GroupId,
    action: &str,
    input: &Map<String, Value>,
) -> Result<Vec<bool>> {
    let start = input
        .get("start")
        .and_then(Value::as_u64)
        .ok_or("fixture start required")?;
    let count = input
        .get("count")
        .and_then(Value::as_u64)
        .ok_or("fixture count required")?;
    let end = start
        .checked_add(count)
        .filter(|end| *end <= 4097 && count <= 64)
        .ok_or("fixture batch exceeds its envelope")?;
    let storage = session.storage();
    if action == "fixture_selector_history" && input.get("retireFirst") == Some(&Value::Bool(true)) {
        let id = fixture_id(0x9d, start);
        let row = storage.get_message(&id).map_err(|error| error.to_string())?;
        if &row.group_id != group || row.state != MessageState::Sent {
            return Err("fixture selector record has different scope or state".into());
        }
        storage.update_message_state(&id, MessageState::Processed).map_err(|error| error.to_string())?;
        return Ok(Vec::new());
    }
    if action == "fixture_ingress_markers" {
        for number in start..end {
            storage
                .put_ingress_dedup_marker(&fixture_id(0x9e, number))
                .map_err(|error| error.to_string())?;
        }
        let probes: Vec<u64> = serde_json::from_value(
            input
                .get("probes")
                .cloned()
                .ok_or("marker probes required")?,
        )
        .map_err(|error| error.to_string())?;
        if probes.len() > 4 {
            return Err("fixture probes exceed their envelope".into());
        }
        return probes
            .into_iter()
            .map(|number| {
                storage
                    .has_ingress_dedup_marker(&fixture_id(0x9e, number))
                    .map_err(|error| error.to_string())
            })
            .collect();
    }
    let epoch = session.epoch(group).map_err(|error| error.to_string())?;
    if epoch == 0 {
        return Err("fixture requires an established mutable epoch".into());
    }
    let mut transport: TransportMessage = serde_json::from_value(
        input
            .get("transport")
            .cloned()
            .ok_or("fixture envelope required")?,
    )
    .map_err(|error| error.to_string())?;
    // These are synthetic Sent rows. Give them valid storage framing and a
    // non-OpenMLS content type without retaining any signed fixture payload.
    transport.payload.clear();
    let payload = StoredMessagePayload::raw_transport(transport)
        .encode()
        .map_err(|error| error.to_string())?;
    for number in start..end {
        // Account arrival numbers can be used by unrelated groups. Keep two
        // different epochs together in each sparse radix subtree so its
        // summary cannot prove absence without opening the committed links.
        if number % 2 == 0 {
            storage
                .align_fixture_arrivals(4096)
                .map_err(|error| error.to_string())?;
        }
        storage
            .put_message(&MessageRecord {
                id: fixture_id(0x9d, number),
                group_id: group.clone(),
                epoch: EpochId(if number % 2 == 0 {
                    epoch - 1
                } else {
                    epoch + 64
                }),
                state: MessageState::Sent,
                payload: payload.clone(),
                deferred_peel: None,
            })
            .map_err(|error| error.to_string())?;
    }
    Ok(Vec::new())
}
