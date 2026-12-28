//! Accepted relay envelopes awaiting canonical ownership. Only outstanding
//! input is stored here. The scoped transaction transfers ownership and
//! removes the envelope together with its canonical disposition.
use super::*;

pub(super) const FAMILY: &str = "retained_live_custody";
const MAX_EVENTS: usize = 16;

#[derive(Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(super) struct Directory(BTreeMap<String, Pointer>);

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Payload {
    Relay(Vec<Value>),
    WithArrivals { events: Vec<Value>, arrivals: BTreeMap<String, u64> },
}

pub(super) struct Queue {
    owner: String,
    events: Vec<Value>,
    arrivals: BTreeMap<String, u64>,
    pub(super) admitting: bool,
}

fn name(cipher: &RecordCipher, owner: &str) -> Result<String> {
    cipher.operation_key(&format!("live-custody/{owner}")).map_err(|_| corrupt())
}

impl Directory {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn validate(&self, revision: u64) -> Result<()> {
        if self.0.len() > MAX_GROUPS + 1 {
            return Err(corrupt());
        }
        for (owner, point) in &self.0 {
            if owner != ACCOUNT {
                parse_group_hex(owner)?;
            }
            if point.revision == 0 || point.revision > revision || point.sealed_bytes > RECORD_LIMIT + 30 {
                return Err(corrupt());
            }
        }
        Ok(())
    }

    pub(super) fn work(&self) -> impl Iterator<Item = (u64, &str)> {
        self.0.iter().map(|(owner, pointer)| (pointer.revision, owner.as_str()))
    }

    pub(super) fn contains(&self, owner: &str) -> bool {
        self.0.contains_key(owner)
    }

    pub(super) fn open(&self, store: &mut Store<'_>, owner: &str) -> Result<Queue> {
        let (events, arrivals) = match self.0.get(owner) {
            Some(point) => match store.read(FAMILY, &name(&store.cipher, owner)?, point, RECORD_LIMIT)? {
                Payload::Relay(events) => (events, BTreeMap::new()),
                Payload::WithArrivals { events, arrivals } => (events, arrivals),
            },
            None => (Vec::new(), BTreeMap::new()),
        };
        let mut ids = std::collections::BTreeSet::new();
        if events.len() > MAX_EVENTS || events.iter().any(|event| !event["id"].as_str().is_some_and(|id| {
            id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) && ids.insert(id)
        })) {
            return Err(corrupt());
        }
        let mut ordinals = std::collections::BTreeSet::new();
        if arrivals.iter().any(|(id, ordinal)| owner == ACCOUNT || !ids.contains(id.as_str())
            || *ordinal == 0 || !ordinals.insert(*ordinal))
        {
            return Err(corrupt());
        }
        Ok(Queue {owner:owner.to_owned(), events, arrivals, admitting:false})
    }

    pub(super) fn commit(&mut self, store: &mut Store<'_>, revision: u64, queue: Queue) -> Result<()> {
        let key = name(&store.cipher, &queue.owner)?;
        if queue.events.is_empty() {
            self.0.remove(&queue.owner).ok_or_else(corrupt)?;
            live::remove(store, FAMILY, &key)?;
        } else {
            let payload = if queue.arrivals.is_empty() {
                Payload::Relay(queue.events)
            } else {
                Payload::WithArrivals {events:queue.events, arrivals:queue.arrivals}
            };
            let point = store.write(FAMILY, &key, revision, &payload, RECORD_LIMIT)?;
            self.0.insert(queue.owner, point);
        }
        self.validate(revision)
    }
}

impl Queue {
    pub(super) fn accept(&mut self, events: impl IntoIterator<Item = Value>) -> Result<(usize, usize)> {
        let mut bytes = serde_json::to_vec(&self.events).map_err(|_| corrupt())?.len();
        let mut accepted = 0;
        let mut refused = 0;
        for event in events {
            if self.events.iter().any(|owned| owned["id"] == event["id"]) {
                continue;
            }
            let size = serde_json::to_vec(&event).map_err(|_| corrupt())?.len();
            if refused > 0 || self.events.len() == MAX_EVENTS || bytes + size + 1 > RECORD_LIMIT {
                // Keep the accepted prefix and leave the relay window open
                // for every new input beyond the first refusal.
                refused += 1;
                continue;
            }
            self.events.push(event);
            bytes += size + 1;
            accepted += 1;
        }
        self.admitting |= accepted != 0;
        Ok((accepted, refused))
    }

    pub(super) fn accept_release(&mut self, ordinal: u64, event: Value) -> Result<()> {
        let id = event["id"].as_str().ok_or_else(corrupt)?.to_owned();
        if self.accept([event])?.1 != 0 {
            return Err(ELECTIVE_CAPACITY.into());
        }
        if self.arrivals.insert(id, ordinal).is_some_and(|prior| prior != ordinal) {
            return Err(corrupt());
        }
        Ok(())
    }

    pub(super) fn original_arrival(&self, id: &str) -> Option<u64> {
        self.arrivals.get(id).copied()
    }

    pub(super) fn owns(&self, owner: &str) -> bool {
        self.owner == owner
    }

    pub(super) fn first(&self) -> Result<Value> {
        self.events.first().cloned().ok_or_else(corrupt)
    }

    pub(super) fn remove_first(&mut self) {
        if let Some(id) = self.events.remove(0)["id"].as_str() {
            self.arrivals.remove(id);
        }
    }
}
