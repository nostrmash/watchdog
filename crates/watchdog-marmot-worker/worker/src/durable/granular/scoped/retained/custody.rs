//! Accepted relay envelopes awaiting canonical ownership. Only outstanding
//! input is stored here. The scoped transaction transfers ownership and
//! removes the envelope together with its canonical disposition.
use super::*;

pub(super) const FAMILY: &str = "retained_live_custody";
const MAX_EVENTS: usize = 16;

#[derive(Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(super) struct Directory(BTreeMap<String, QueueLink>);

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum QueueLink {
    WithReleases {
        body: Pointer,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mixed: bool,
    },
    Regular(Pointer),
}

impl QueueLink {
    fn body(&self) -> &Pointer {
        match self { Self::WithReleases {body, ..} | Self::Regular(body) => body }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Payload<E = Vec<Value>, A = BTreeMap<String, u64>> {
    Relay(E),
    WithArrivals { events: E, arrivals: A },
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
        for (owner, link) in &self.0 {
            if owner != ACCOUNT {
                parse_group_hex(owner)?;
            }
            let point = link.body();
            if point.revision == 0 || point.revision > revision || point.sealed_bytes > RECORD_LIMIT + 30 {
                return Err(corrupt());
            }
        }
        Ok(())
    }

    pub(super) fn work(&self) -> impl Iterator<Item = (u64, &str)> {
        self.0.iter().map(|(owner, link)| (link.body().revision, owner.as_str()))
    }

    pub(super) fn contains(&self, owner: &str) -> bool {
        self.0.contains_key(owner)
    }

    pub(super) fn released_only(&self, owner: &str) -> bool {
        matches!(self.0.get(owner), Some(QueueLink::WithReleases { mixed:false, .. }))
    }

    pub(super) fn has_releases(&self, owner: &str) -> bool {
        matches!(self.0.get(owner), Some(QueueLink::WithReleases { .. }))
    }

    pub(super) fn open(&self, store: &mut Store<'_>, owner: &str) -> Result<Queue> {
        let (events, arrivals) = match self.0.get(owner) {
            Some(link) => match store.read::<Payload>(FAMILY, &name(&store.cipher, owner)?, link.body(), RECORD_LIMIT)? {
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
            || matches!(self.0.get(owner), Some(QueueLink::WithReleases {mixed, ..})
                if arrivals.is_empty() || *mixed != (arrivals.len() != events.len()))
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
            let payload = if queue.arrivals.is_empty() { Payload::Relay(&queue.events) }
                else { Payload::WithArrivals {events:&queue.events, arrivals:&queue.arrivals} };
            let point = store.write(FAMILY, &key, revision, &payload, RECORD_LIMIT)?;
            let link = if queue.arrivals.is_empty() { QueueLink::Regular(point) }
                else { QueueLink::WithReleases {body:point,mixed:queue.arrivals.len() != queue.events.len()} };
            self.0.insert(queue.owner, link);
        }
        self.validate(revision)
    }
}

impl Queue {
    pub(super) fn accept(&mut self, events: impl IntoIterator<Item = Value>) -> Result<(usize, usize)> {
        self.accept_with_overhead(events, Self::arrival_overhead(&self.arrivals)?)
    }

    fn arrival_overhead(arrivals: &BTreeMap<String, u64>) -> Result<usize> {
        if arrivals.is_empty() { return Ok(0); }
        let payload = Payload::WithArrivals {events: [0_u8; 0], arrivals};
        Ok(serde_json::to_vec(&payload).map_err(|_| corrupt())?.len() - 2)
    }

    fn accept_with_overhead(&mut self, events: impl IntoIterator<Item = Value>, overhead: usize) -> Result<(usize, usize)> {
        let mut bytes = serde_json::to_vec(&self.events).map_err(|_| corrupt())?.len();
        if overhead + bytes > RECORD_LIMIT { return Err(ELECTIVE_CAPACITY.into()); }
        let mut accepted = 0;
        let mut refused = 0;
        for event in events {
            if self.events.iter().any(|owned| owned["id"] == event["id"]) {
                continue;
            }
            let size = serde_json::to_vec(&event).map_err(|_| corrupt())?.len();
            let separator = usize::from(!self.events.is_empty());
            if refused > 0 || self.events.len() == MAX_EVENTS || overhead + bytes + size + separator > RECORD_LIMIT {
                // Keep the accepted prefix and leave the relay window open
                // for every new input beyond the first refusal.
                refused += 1;
                continue;
            }
            self.events.push(event);
            bytes += size + separator;
            accepted += 1;
        }
        self.admitting |= accepted != 0;
        Ok((accepted, refused))
    }

    pub(super) fn accept_release(&mut self, ordinal: u64, event: Value) -> Result<()> {
        let id = event["id"].as_str().ok_or_else(corrupt)?.to_owned();
        let mut arrivals = self.arrivals.clone();
        if arrivals.insert(id.clone(), ordinal).is_some_and(|prior| prior != ordinal) {
            return Err(corrupt());
        }
        // Custody now owns the exact representation the native ring released.
        // Another valid signature of the same Nostr ID may already be queued.
        let overhead = Self::arrival_overhead(&arrivals)?;
        if let Some(index) = self.events.iter().position(|saved| saved["id"] == id) {
            let bytes = serde_json::to_vec(&self.events).map_err(|_| corrupt())?.len();
            let previous = serde_json::to_vec(&self.events[index]).map_err(|_| corrupt())?.len();
            let replacement = serde_json::to_vec(&event).map_err(|_| corrupt())?.len();
            if overhead + bytes - previous + replacement > RECORD_LIMIT {
                return Err(ELECTIVE_CAPACITY.into());
            }
            self.events[index] = event;
        } else if self.accept_with_overhead([event], overhead)?.1 != 0 {
            return Err(ELECTIVE_CAPACITY.into());
        }
        self.arrivals = arrivals;
        Ok(())
    }

    pub(super) fn original_arrival(&self, id: &str) -> Option<u64> {
        self.arrivals.get(id).copied()
    }

    pub(super) fn owns(&self, owner: &str) -> bool {
        self.owner == owner
    }

    pub(super) fn owns_signed_event(&self, event: &Value) -> bool {
        self.events.iter().any(|saved| saved == event)
    }

    pub(super) fn first(&self) -> Result<Value> {
        self.events.first().cloned().ok_or_else(corrupt)
    }

    pub(super) fn remove_first(&mut self) {
        self.remove(0);
    }

    pub(super) fn first_runnable(&self, removed: bool) -> Option<(usize, Value)> {
        if !removed && !self.arrivals.is_empty() {
            return self.events.iter().enumerate()
                .filter_map(|(index, event)| Some((self.arrivals.get(event["id"].as_str()?)?, index, event)))
                .min_by_key(|(ordinal, _, _)| *ordinal)
                .map(|(_, index, event)| (index, event.clone()));
        }
        self.events.iter().enumerate().find(|(_, event)| {
            !removed || event["id"].as_str().is_some_and(|id| !self.arrivals.contains_key(id))
        }).map(|(index, event)| (index, event.clone()))
    }

    pub(super) fn remove(&mut self, index: usize) {
        if let Some(id) = self.events.remove(index)["id"].as_str() {
            self.arrivals.remove(id);
        }
    }
}
