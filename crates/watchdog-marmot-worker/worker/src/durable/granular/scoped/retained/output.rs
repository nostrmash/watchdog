//! Pending canonical output held under the live ScopedAccount root.
use super::*;
use cgka_traits::{GroupEvent, GroupId};
use marmot_worker_runtime::pending_output_identity;
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) const FAMILY: &str = "retained_live_output";

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Slot {
    ordinal: u64,
    event: GroupEvent,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Root {
    last: u64,
    groups: BTreeMap<String, Pointer>,
}

pub(super) struct View {
    group: GroupId,
    slots: Vec<Slot>,
}

fn owner(group: &GroupId) -> String {
    hex::encode(group.as_slice())
}

fn key(cipher: &RecordCipher, group: &str) -> Result<String> {
    cipher
        .operation_key(&format!("live-output/{group}"))
        .map_err(|_| corrupt())
}

pub(super) fn check_import(groups: &HashSet<GroupId>, events: &[GroupEvent]) -> Result<()> {
    let mut ids = HashSet::new();
    for event in events {
        let (group, id) = pending_output_identity(event).map_err(|_| corrupt())?;
        if !groups.contains(&group) || !ids.insert(id) {
            return Err(corrupt());
        }
    }
    Ok(())
}

fn import_slots(
    events: impl IntoIterator<Item = GroupEvent>,
    last: &mut u64,
) -> Result<BTreeMap<String, Vec<Slot>>> {
    let mut groups: BTreeMap<String, Vec<Slot>> = BTreeMap::new();
    for event in events {
        let (group, _) = pending_output_identity(&event).map_err(|_| corrupt())?;
        *last = last.checked_add(1).ok_or_else(corrupt)?;
        groups.entry(owner(&group)).or_default().push(Slot { ordinal: *last, event });
    }
    Ok(groups)
}

#[cfg(all(mdk_selected_queries, marmot_compatible_reader))]
pub(super) fn import_body_bytes(cipher: &RecordCipher, revision: u64, events: &[GroupEvent]) -> Result<u64> {
    let mut last = 0;
    import_slots(events.iter().cloned(), &mut last)?.into_iter().try_fold(0_u64, |total, (tag, slots)| {
        let name = key(cipher, &tag)?;
        cipher.seal(Store::scope(FAMILY, &name, revision), &slots, RECORD_LIMIT)
            .map(|body| total + body.len() as u64).map_err(|error| error.to_string())
    })
}

impl Root {
    pub(super) fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn groups(&self) -> impl Iterator<Item = (&str, u64)> {
        self.groups.iter().map(|(group, pointer)| (group.as_str(), pointer.revision))
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn contains_group(&self, group: &GroupId, revision: u64) -> Result<bool> {
        let Some(pointer) = self.groups.get(&owner(group)) else {
            return Ok(false);
        };
        if pointer.revision > revision {
            return Err(corrupt());
        }
        Ok(true)
    }

    pub(super) fn open(
        &self,
        store: &mut Store<'_>,
        revision: u64,
        group: &GroupId,
        known: &HashSet<GroupId>,
    ) -> Result<View> {
        let known: HashSet<_> = known.iter().map(owner).collect();
        if self
            .groups
            .iter()
            .any(|(tag, pointer)| !known.contains(tag) || pointer.revision > revision)
        {
            return Err(corrupt());
        }
        let tag = owner(group);
        let slots: Vec<Slot> = match self.groups.get(&tag) {
            Some(pointer) => {
                store.read(FAMILY, &key(&store.cipher, &tag)?, pointer, RECORD_LIMIT)?
            }
            None => Vec::new(),
        };
        let mut ids = HashSet::new();
        let mut seen = 0;
        for slot in &slots {
            let (owner, id) = pending_output_identity(&slot.event).map_err(|_| corrupt())?;
            if &owner != group
                || !ids.insert(id)
                || slot.ordinal <= seen
                || slot.ordinal > self.last
            {
                return Err(corrupt());
            }
            seen = slot.ordinal;
        }
        Ok(View {
            group: group.clone(),
            slots,
        })
    }

    pub(super) fn import(
        &mut self,
        store: &mut Store<'_>,
        revision: u64,
        events: Vec<GroupEvent>,
    ) -> Result<()> {
        for (tag, slots) in import_slots(events, &mut self.last)? {
            let pointer = store.write(
                FAMILY,
                &key(&store.cipher, &tag)?,
                revision,
                &slots,
                RECORD_LIMIT,
            )?;
            self.groups.insert(tag, pointer);
        }
        Ok(())
    }

    pub(super) fn commit(
        &mut self,
        store: &mut Store<'_>,
        revision: u64,
        previous: View,
        events: Vec<GroupEvent>,
    ) -> Result<bool> {
        let mut ordinals = HashMap::new();
        for slot in &previous.slots {
            let (_, id) = pending_output_identity(&slot.event).map_err(|_| corrupt())?;
            ordinals.insert(id, slot.ordinal);
        }
        let mut ids = HashSet::new();
        let mut slots = Vec::new();
        for event in events {
            let (group, id) = pending_output_identity(&event).map_err(|_| corrupt())?;
            if group != previous.group || !ids.insert(id.clone()) {
                return Err(corrupt());
            }
            let ordinal = match ordinals.get(&id) {
                Some(ordinal) => *ordinal,
                None => {
                    self.last = self.last.checked_add(1).ok_or_else(corrupt)?;
                    self.last
                }
            };
            slots.push(Slot { ordinal, event });
        }
        slots.sort_unstable_by_key(|slot| slot.ordinal);
        if slots == previous.slots {
            return Ok(false);
        }
        let tag = owner(&previous.group);
        let name = key(&store.cipher, &tag)?;
        if slots.is_empty() {
            self.groups.remove(&tag);
            store
                .sql
                .exec(
                    "DELETE FROM marmot_granular WHERE generation = ? AND family = ? AND name = ?",
                    vec![(GENERATION as i64).into(), FAMILY.into(), name.into()],
                )
                .map_err(|error| error.to_string())?;
        } else {
            let pointer = store.write(FAMILY, &name, revision, &slots, RECORD_LIMIT)?;
            self.groups.insert(tag, pointer);
        }
        Ok(true)
    }
}

impl View {
    pub(super) fn events(&self) -> impl Iterator<Item = &GroupEvent> {
        self.slots.iter().map(|slot| &slot.event)
    }
}
