//! Account-wide native message identity to authenticated arrival location.
use super::{display, Fallible, Pointer, Store};
use cgka_traits::{GroupId, MessageId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const BUCKET_ENTRIES: usize = 16;
const NODE_BYTES: usize = 16 * 1024;
const TOKEN_DIGITS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Location {
    pub(super) group: GroupId,
    pub(super) ordinal: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct IdIndex(Option<Pointer>);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: MessageId,
    at: Location,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "children")]
enum Node {
    Bucket(BTreeMap<String, Entry>),
    Branch(BTreeMap<u8, Pointer>),
}

#[derive(Clone, Copy)]
pub(super) enum IndexKind {
    Message,
    #[cfg(mdk_selected_queries)]
    Restored(u64),
    ProcessedTransport,
    Ingress,
}

impl IndexKind {
    fn name(self, prefix: &str) -> String {
        let family = match self {
            Self::Message => "mdk-message-id",
            #[cfg(mdk_selected_queries)]
            Self::Restored(namespace) => return format!("mdk-message-id/{namespace:016x}/{prefix}"),
            Self::ProcessedTransport => "retained_live_processed_transport",
            Self::Ingress => "retained_live_ingress_ids",
        };
        format!("{family}/{prefix}")
    }

    fn key(self, db: &Store<'_>, id: &MessageId) -> Fallible<String> {
        let domain = match self {
            Self::Message => "mdk-native-id",
            #[cfg(mdk_selected_queries)]
            Self::Restored(_) => "mdk-native-id",
            Self::ProcessedTransport => "mdk-processed-transport-id",
            Self::Ingress => "mdk-ingress-id",
        };
        db.cipher()?
            .operation_key(&format!("{domain}\0{}", hex::encode(id.as_slice())))
            .map_err(display)
    }
}

fn load(db: &mut Store<'_>, kind: IndexKind, prefix: &str, point: Option<&Pointer>) -> Fallible<Option<Node>> {
    let path = kind.name(prefix);
    let sealed_limit = NODE_BYTES + 30 + usize::from(Store::compact(&path));
    let Some(point) = point else {
        if db.raw_bounded(&path, sealed_limit)?.is_some() {
            return Err("unreferenced message identity index node".into());
        }
        return Ok(None);
    };
    let (revision, sealed) = db
        .raw_bounded(&path, sealed_limit)?
        .ok_or("missing message identity index node")?;
    if revision != point.revision || Sha256::digest(&sealed)[..] != point.digest {
        return Err("message identity index proof conflicts with authority".into());
    }
    let node: Node = db.decode_bounded(&path, revision, &sealed, NODE_BYTES, None)?;
    match &node {
        Node::Bucket(entries) => {
            if entries.is_empty() || entries.len() > BUCKET_ENTRIES {
                return Err("invalid message identity bucket size".into());
            }
            for (token, entry) in entries {
                if !token.starts_with(prefix)
                    || *token != kind.key(db, &entry.id)?
                    || entry.at.ordinal == 0
                {
                    return Err("message identity bucket contains an invalid entry".into());
                }
            }
        }
        Node::Branch(children) => {
            if prefix.len() == TOKEN_DIGITS
                || children.is_empty()
                || children.iter().any(|(digit, pointer)| {
                    !digit.is_ascii_hexdigit()
                        || digit.is_ascii_uppercase()
                        || pointer.revision > revision
                })
            {
                return Err("invalid message identity index branch".into());
            }
        }
    }
    Ok(Some(node))
}

fn save(db: &mut Store<'_>, kind: IndexKind, prefix: &str, revision: i64, node: &Node) -> Fallible<Pointer> {
    if serde_json::to_vec(node).map_err(display)?.len() > NODE_BYTES {
        return Err("message identity index node exceeds its envelope".into());
    }
    db.write(&kind.name(prefix), revision, node)
}

impl IdIndex {
    pub(super) fn find(&self, db: &mut Store<'_>, id: &MessageId) -> Fallible<Option<Location>> {
        self.find_in(db, IndexKind::Message, id)
    }

    pub(super) fn find_in(&self, db: &mut Store<'_>, kind: IndexKind, id: &MessageId) -> Fallible<Option<Location>> {
        let token = kind.key(db, id)?;
        let mut point = self.0.clone();
        for depth in 0..=TOKEN_DIGITS {
            match load(db, kind, &token[..depth], point.as_ref())? {
                Some(Node::Branch(mut children)) => {
                    point = children.remove(&token.as_bytes()[depth])
                }
                Some(Node::Bucket(mut bucket)) => {
                    let Some(entry) = bucket.remove(&token) else {
                        return Ok(None);
                    };
                    if &entry.id != id {
                        return Err("distinct native message identity at the same token".into());
                    }
                    return Ok(Some(entry.at));
                }
                None => return Ok(None),
            }
        }
        Err("message identity index proof exceeded its height".into())
    }

    #[cfg(archive_ledger)]
    pub(super) fn check_missing_proof(&self, db: &mut Store<'_>, id: &MessageId) -> Fallible<()> {
        if self.find(db, id)?.is_none() {
            return Err("test requires a present message identity".into());
        }
        let result = db.sql.transaction(|| {
            db.sql
                .exec(
                    "DELETE FROM probe_record WHERE name=?",
                    vec![IndexKind::Message.name("").into()],
                )
                .map_err(display)?;
            let refusal = self
                .find(db, id)
                .expect_err("missing identity index must not become absence");
            if refusal != "missing message identity index node" {
                return Err(refusal);
            }
            Err::<(), String>("revert isolated identity damage".into())
        });
        if result.as_ref().err().map(String::as_str) != Some("revert isolated identity damage") {
            return result;
        }
        Ok(())
    }

    #[cfg(mdk_selected_queries)]
    pub(super) fn drain_transport_owner(
        &mut self, db: &mut Store<'_>, revision: i64, group: &GroupId, after: String,
    ) -> Fallible<Option<String>> {
        if !after.is_empty() && (after.len() != TOKEN_DIGITS
            || !after.bytes().all(|digit| digit.is_ascii_hexdigit() && !digit.is_ascii_uppercase()))
        {
            return Err("invalid detached transport cursor".into());
        }
        let mut scan = TransportOwnerScan {db, group, after, nodes: 0, matches: Vec::new(), more: false};
        if let Some(root) = &self.0 {
            scan.visit("", root)?;
        }
        for entry in scan.matches {
            self.edit_in(scan.db, IndexKind::ProcessedTransport, revision, &entry.id, Some(&entry.at), None)?;
        }
        Ok(scan.more.then_some(scan.after))
    }

    pub(super) fn edit(
        &mut self,
        db: &mut Store<'_>,
        revision: i64,
        id: &MessageId,
        expected: Option<&Location>,
        target: Option<Location>,
    ) -> Fallible<()> {
        self.edit_in(db, IndexKind::Message, revision, id, expected, target)
    }

    pub(super) fn edit_in(
        &mut self,
        db: &mut Store<'_>,
        kind: IndexKind,
        revision: i64,
        id: &MessageId,
        expected: Option<&Location>,
        target: Option<Location>,
    ) -> Fallible<()> {
        let token = kind.key(db, id)?;
        self.0 = Edit {
            db,
            kind,
            token: &token,
            id,
            revision,
            expected,
            target,
        }
        .at(0, self.0.as_ref())?;
        Ok(())
    }
}

#[cfg(mdk_selected_queries)]
struct TransportOwnerScan<'a, 'b> {
    db: &'a mut Store<'b>,
    group: &'a GroupId,
    after: String,
    nodes: usize,
    matches: Vec<Entry>,
    more: bool,
}

#[cfg(mdk_selected_queries)]
impl TransportOwnerScan<'_, '_> {
    fn visit(&mut self, prefix: &str, point: &Pointer) -> Fallible<()> {
        if self.more || self.after.get(..prefix.len()).is_some_and(|prior| prefix < prior) {
            return Ok(());
        }
        if self.nodes == 96 || self.matches.len() == 8 {
            self.more = true;
            return Ok(());
        }
        self.nodes += 1;
        match load(self.db, IndexKind::ProcessedTransport, prefix, Some(point))? {
            Some(Node::Branch(children)) => {
                for (digit, child) in children {
                    self.visit(&format!("{prefix}{}", char::from(digit)), &child)?;
                    if self.more { break; }
                }
            }
            Some(Node::Bucket(entries)) => {
                for (token, entry) in entries {
                    if token <= self.after { continue; }
                    if self.matches.len() == 8 {
                        self.more = true;
                        break;
                    }
                    self.after = token;
                    if &entry.at.group == self.group {
                        self.matches.push(entry);
                    }
                }
            }
            None => return Err("missing detached transport ownership proof".into()),
        }
        Ok(())
    }
}

struct Edit<'a, 'b> {
    db: &'a mut Store<'b>,
    kind: IndexKind,
    token: &'a str,
    id: &'a MessageId,
    revision: i64,
    expected: Option<&'a Location>,
    target: Option<Location>,
}

impl Edit<'_, '_> {
    fn at(&mut self, depth: usize, point: Option<&Pointer>) -> Fallible<Option<Pointer>> {
        let prefix = &self.token[..depth];
        let node = load(self.db, self.kind, prefix, point)?;
        if let Some(Node::Branch(mut children)) = node {
            let digit = self.token.as_bytes()[depth];
            if let Some(updated) = self.at(depth + 1, children.get(&digit))? {
                children.insert(digit, updated);
            } else {
                children.remove(&digit);
            }
            if children.is_empty() {
                return self.remove(prefix);
            }
            return save(self.db, self.kind, prefix, self.revision, &Node::Branch(children)).map(Some);
        }
        let mut entries = match node {
            Some(Node::Bucket(entries)) => entries,
            _ => BTreeMap::new(),
        };
        let found = entries.remove(self.token);
        if found.as_ref().is_some_and(|entry| &entry.id != self.id)
            || found.as_ref().map(|entry| &entry.at) != self.expected
        {
            return Err("message identity mutation conflicts with authenticated presence".into());
        }
        if let Some(at) = self.target.clone() {
            entries.insert(
                self.token.to_owned(),
                Entry {
                    id: self.id.clone(),
                    at,
                },
            );
        }
        if entries.is_empty() {
            return self.remove(prefix);
        }
        write_bucket(self.db, self.kind, prefix, self.revision, entries).map(Some)
    }

    fn remove(&mut self, prefix: &str) -> Fallible<Option<Pointer>> {
        self.db.remove_ledger_row(&self.kind.name(prefix))?;
        Ok(None)
    }
}

fn write_bucket(
    db: &mut Store<'_>,
    kind: IndexKind,
    prefix: &str,
    revision: i64,
    entries: BTreeMap<String, Entry>,
) -> Fallible<Pointer> {
    if entries.len() <= BUCKET_ENTRIES {
        return save(db, kind, prefix, revision, &Node::Bucket(entries));
    }
    if prefix.len() >= TOKEN_DIGITS {
        return Err("message identity bucket split exceeded the token".into());
    }
    let mut partitions: BTreeMap<u8, BTreeMap<String, Entry>> = BTreeMap::new();
    for (token, entry) in entries {
        partitions
            .entry(token.as_bytes()[prefix.len()])
            .or_default()
            .insert(token, entry);
    }
    let mut children = BTreeMap::new();
    for (digit, entries) in partitions {
        let child = format!("{prefix}{}", char::from(digit));
        if db.raw_bounded(&kind.name(&child), NODE_BYTES + 30)?.is_some() {
            return Err("unreferenced message identity index child".into());
        }
        children.insert(digit, write_bucket(db, kind, &child, revision, entries)?);
    }
    save(db, kind, prefix, revision, &Node::Branch(children))
}
