//! Installed only in a local archived checkout by run.sh.
use super::{sql_blob, sql_i64, AccountSql};
use cgka_traits::storage::{MessageStorage, StorageProvider};
use cgka_traits::{GroupId, KeyPackageSource, MessageId};
use chacha20poly1305::{
    aead::{Aead, Payload},
    ChaCha20Poly1305, KeyInit, Nonce,
};
use marmot_worker_runtime::{ProbeDocument, ProbeStorage, Session};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use worker::SqlStorageValue;
use zeroize::Zeroizing;

type Fallible<T> = Result<T, String>;
const KEY_VERSION: u8 = 1;
const FORMAT: u8 = 1;
const LIMIT: usize = 512 * 1024;
const GROUP_FIELDS: &[&str] = &[
    "groups",
    "admissions",
    "forgotten",
    "routes",
    "rosters",
    "messages",
    "queued",
    "own_commits",
    "changes",
    "fanouts",
    "leaves",
    "disband_requests",
    "disband_candidates",
    "tombstones",
    "welcomes",
    "features",
    "markers",
    "history_keys",
    "expectations",
    "passes",
    "deferred",
    "pending_events",
    "authorities",
    "processed",
    "snapshots",
    "checkpoints",
    "group_maintenance",
    "obligations",
    "evolutions",
    "transport_fanouts",
    "observed_leaves",
    "sync_cursors",
    "wakes",
    "floors",
];

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Counts {
    rows_read: usize,
    sealed_bytes_read: usize,
    rows_written: usize,
    rows_deleted: usize,
    plain_bytes_written: usize,
    sealed_bytes_written: usize,
}

#[derive(Clone, Serialize, Deserialize)]
struct Pointer {
    revision: i64,
    digest: [u8; 32],
}

#[derive(Clone, Serialize, Deserialize)]
struct Authority {
    group: String,
    expected: BTreeMap<String, Pointer>,
}

#[derive(Default, Serialize, Deserialize)]
struct MlsIndex {
    next: u64,
    by_key: BTreeMap<String, MlsSlot>,
}

#[derive(Serialize, Deserialize)]
struct MlsSlot {
    ordinal: u64,
    pointer: Pointer,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct MlsPair {
    key_hex: String,
    value_hex: String,
}

struct Store<'a> {
    sql: &'a AccountSql,
    master: &'a [u8; 32],
    project: &'a str,
    account: String,
    generation: u64,
    io: BTreeMap<String, Counts>,
}

fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn family(name: &str) -> &str {
    name.split('/').next().unwrap_or(name)
}

fn require_provider<S: StorageProvider + Send + Sync>(_: &S)
where
    S::Mls: Send + Sync,
{
}

impl Store<'_> {
    fn cipher(&self, name: &str) -> Fallible<ChaCha20Poly1305> {
        let info = serde_json::to_vec(&(KEY_VERSION, self.project, &self.account, family(name)))
            .map_err(display)?;
        let mut key = Zeroizing::new([0u8; 32]);
        hkdf::Hkdf::<Sha256>::new(Some(b"watchdog/marmot/local-probe/record"), self.master)
            .expand(&info, &mut *key)
            .map_err(|_| "record key derivation failed")?;
        Ok(ChaCha20Poly1305::new((&*key).into()))
    }

    fn aad(&self, name: &str, revision: i64) -> Fallible<Vec<u8>> {
        serde_json::to_vec(&(
            FORMAT,
            KEY_VERSION,
            self.project,
            &self.account,
            self.generation,
            name,
            revision,
        ))
        .map_err(display)
    }

    fn encode(
        &self,
        name: &str,
        revision: i64,
        data: &impl Serialize,
    ) -> Fallible<(Vec<u8>, usize)> {
        let plain = Zeroizing::new(serde_json::to_vec(data).map_err(display)?);
        if plain.len() > LIMIT {
            return Err("record plaintext exceeds limit".into());
        }
        let mut nonce = [0u8; 12];
        getrandom::getrandom(&mut nonce).map_err(display)?;
        let sealed = self
            .cipher(name)?
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &plain,
                    aad: &self.aad(name, revision)?,
                },
            )
            .map_err(|_| "record encryption failed")?;
        let mut blob = vec![FORMAT, KEY_VERSION];
        blob.extend_from_slice(&nonce);
        blob.extend_from_slice(&sealed);
        Ok((blob, plain.len()))
    }

    fn decode<T: serde::de::DeserializeOwned>(
        &self,
        name: &str,
        revision: i64,
        blob: &[u8],
    ) -> Fallible<T> {
        if !(30..=LIMIT + 30).contains(&blob.len()) || blob[..2] != [FORMAT, KEY_VERSION] {
            return Err("record header or size invalid".into());
        }
        let nonce = Nonce::try_from(&blob[2..14]).map_err(|_| "record nonce is invalid")?;
        let plain = Zeroizing::new(
            self.cipher(name)?
                .decrypt(
                    &nonce,
                    Payload {
                        msg: &blob[14..],
                        aad: &self.aad(name, revision)?,
                    },
                )
                .map_err(|_| "record authentication failed")?,
        );
        serde_json::from_slice(&plain).map_err(display)
    }

    fn raw(&mut self, name: &str) -> Fallible<Option<(i64, Vec<u8>)>> {
        let found = self
            .sql
            .exec(
                "SELECT revision, CASE WHEN length(sealed) <= ? THEN sealed END FROM probe_record WHERE name = ?",
                vec![((LIMIT + 30) as i64).into(), name.into()],
            )
            .map_err(display)?
            .raw()
            .next()
            .transpose()
            .map_err(display)?;
        found
            .map(|row| {
                let rev = sql_i64(&row[0])?;
                let blob = sql_blob(&row[1])?;
                let count = self.io.entry(family(name).into()).or_default();
                count.rows_read += 1;
                count.sealed_bytes_read += blob.len();
                Ok((rev, blob))
            })
            .transpose()
    }

    fn read<T: serde::de::DeserializeOwned>(
        &mut self,
        authority: &Authority,
        name: &str,
    ) -> Fallible<T> {
        self.maybe_read(authority, name)?
            .ok_or_else(|| "record absent from authority".into())
    }

    fn maybe_read<T: serde::de::DeserializeOwned>(
        &mut self,
        authority: &Authority,
        name: &str,
    ) -> Fallible<Option<T>> {
        if let Some(point) = authority.expected.get(name) {
            return self.read_point(point, name).map(Some);
        }
        if self.raw(name)?.is_some() {
            return Err("unreferenced record at requested identity".into());
        }
        Ok(None)
    }

    fn read_point<T: serde::de::DeserializeOwned>(
        &mut self,
        point: &Pointer,
        name: &str,
    ) -> Fallible<T> {
        let (revision, sealed) = self.raw(name)?.ok_or("required record is missing")?;
        if revision != point.revision || Sha256::digest(&sealed)[..] != point.digest {
            return Err("record conflicts with authority".into());
        }
        self.decode(name, revision, &sealed)
    }

    fn write(&mut self, name: &str, revision: i64, data: &impl Serialize) -> Fallible<Pointer> {
        let (sealed, plain) = self.encode(name, revision, data)?;
        let pointer = Pointer {
            revision,
            digest: Sha256::digest(&sealed).into(),
        };
        let length = sealed.len();
        self.sql
            .exec(
                "INSERT INTO probe_record (name, revision, sealed) VALUES (?, ?, ?)
             ON CONFLICT(name) DO UPDATE SET revision=excluded.revision, sealed=excluded.sealed",
                vec![name.into(), revision.into(), sealed.into()],
            )
            .map_err(display)?;
        let count = self.io.entry(family(name).into()).or_default();
        count.rows_written += 1;
        count.plain_bytes_written += plain;
        count.sealed_bytes_written += length;
        Ok(pointer)
    }

    fn put(
        &mut self,
        root: &mut Authority,
        name: &str,
        revision: i64,
        data: &impl Serialize,
    ) -> Fallible<()> {
        root.expected
            .insert(name.into(), self.write(name, revision, data)?);
        Ok(())
    }

    fn activate(&mut self, expected: i64, root: &Authority) -> Fallible<()> {
        let next = expected.checked_add(1).ok_or("revision overflow")?;
        let rows = self
            .sql
            .exec(
                "UPDATE probe_head SET revision=? WHERE id=1 AND revision=?",
                vec![next.into(), expected.into()],
            )
            .map_err(display)?
            .rows_written();
        if rows != 1 {
            return Err("stale authority writer".into());
        }
        self.write("authority", next, root)?;
        Ok(())
    }

    fn hydrate(&mut self, root: &Authority) -> Fallible<(Session, MlsIndex, Vec<MlsPair>)> {
        let mut doc: Value = self.read(root, "protocol-account")?;
        let group: BTreeMap<String, Value> =
            self.read(root, &format!("protocol-group/{}", root.group))?;
        let mls: MlsIndex = self.read(root, &format!("protocol-mls/{}", root.group))?;
        let mut pairs = Vec::with_capacity(mls.by_key.len());
        for (key, slot) in &mls.by_key {
            let path = format!("mls-item/{}/{}", root.group, slot.ordinal);
            let pair: MlsPair = self.read_point(&slot.pointer, &path)?;
            if &pair.key_hex != key {
                return Err("OpenMLS index disagrees with row".into());
            }
            pairs.push(pair);
        }
        let state = doc["state"]
            .as_object_mut()
            .ok_or("protocol state not an object")?;
        state.extend(group);
        state.insert("mls".into(), json!(pairs));
        // Rehydrate active preparations exactly. The point-only ack path never calls this.
        let mut journal = Vec::new();
        // This fixture has three fixed journal entries. A real manifest needs an
        // authenticated arrival-ordered active index for the bounded live set.
        for name in ["welcome", "alert", "update"] {
            let path = format!("prepared/{name}");
            if root.expected.contains_key(&path) {
                let mut prepared: Value = self.read(root, &path)?;
                if name == "update" {
                    let control: Value = self.read(root, "receipt/update")?;
                    if control["accepted"] == true {
                        prepared["confirmed"] = json!(true);
                        prepared["message_phase"] = json!("relay_accepted");
                        prepared["pending_ref"] = control["pendingRef"].clone();
                    }
                }
                journal.push(prepared);
            }
        }
        state.insert("journal".into(), json!(journal));
        let document: ProbeDocument = serde_json::from_value(doc).map_err(display)?;
        let storage = ProbeStorage::from_document(document).map_err(display)?;
        require_provider(&storage);
        Ok((
            Session::open_probe(storage, &self.account).map_err(display)?,
            mls,
            pairs,
        ))
    }

    fn save_protocol(
        &mut self,
        root: &mut Authority,
        rev: i64,
        session: &Session,
        mut index: MlsIndex,
        before: &[MlsPair],
    ) -> Fallible<Value> {
        let mut doc = serde_json::to_value(session.storage().to_document().map_err(display)?)
            .map_err(display)?;
        let state = doc["state"]
            .as_object_mut()
            .ok_or("protocol state not an object")?;
        let mut group = BTreeMap::new();
        for field in GROUP_FIELDS {
            group.insert(*field, state.remove(*field).ok_or("missing group field")?);
        }
        let pairs: Vec<MlsPair> =
            serde_json::from_value(state.remove("mls").ok_or("missing OpenMLS rows")?)
                .map_err(display)?;
        let journal = state
            .remove("journal")
            .ok_or("missing publication journal")?;
        self.put(root, "protocol-account", rev, &doc)?;
        self.put(root, &format!("protocol-group/{}", root.group), rev, &group)?;
        let mut prior = std::mem::take(&mut index.by_key);
        let baseline = before
            .iter()
            .map(|pair| (&pair.key_hex, pair))
            .collect::<BTreeMap<_, _>>();
        for pair in pairs {
            let existing = prior.remove(&pair.key_hex);
            let slot = match existing {
                Some(slot) if baseline.get(&pair.key_hex) == Some(&&pair) => slot,
                Some(slot) => {
                    let pointer = self.write(
                        &format!("mls-item/{}/{}", root.group, slot.ordinal),
                        rev,
                        &pair,
                    )?;
                    MlsSlot { pointer, ..slot }
                }
                None => {
                    let ordinal = index.next;
                    index.next = index.next.checked_add(1).ok_or("OpenMLS index exhausted")?;
                    let pointer =
                        self.write(&format!("mls-item/{}/{}", root.group, ordinal), rev, &pair)?;
                    MlsSlot { ordinal, pointer }
                }
            };
            index.by_key.insert(pair.key_hex, slot);
        }
        // These are deletions already requested by the OpenMLS operation in
        // the transaction overlay. No host retention predicate runs here.
        for slot in prior.values() {
            let name = format!("mls-item/{}/{}", root.group, slot.ordinal);
            self.sql
                .exec("DELETE FROM probe_record WHERE name = ?", vec![name.into()])
                .map_err(display)?;
            self.io.entry("mls-item".into()).or_default().rows_deleted += 1;
        }
        self.put(root, &format!("protocol-mls/{}", root.group), rev, &index)?;
        // Proof of selection: the protocol path never reads this other scope.
        Ok(journal)
    }
}

pub(super) async fn run(
    sql: &AccountSql,
    master: &[u8; 32],
    project: &str,
    action: &str,
) -> Fallible<Value> {
    sql.exec("CREATE TABLE IF NOT EXISTS probe_head (id INTEGER PRIMARY KEY, account TEXT, generation INTEGER, revision INTEGER)", None).map_err(display)?;
    sql.exec("CREATE TABLE IF NOT EXISTS probe_record (name TEXT PRIMARY KEY, revision INTEGER, sealed BLOB)", None).map_err(display)?;
    if action == "seed" {
        let sender = Session::generate().map_err(display)?;
        let peer = Session::generate().map_err(display)?;
        let relays = vec!["wss://relay.example".to_owned()];
        sender
            .configure(project, &peer.public_key_hex(), &relays, false)
            .map_err(display)?;
        let mut package = peer.fresh_key_package().await.map_err(display)?;
        package.source = Some(KeyPackageSource {
            event_id: MessageId::new(vec![7; 32]),
        });
        let (group, mut welcomes) = sender
            .create_group("welcome", "qualification", vec![package], relays)
            .await
            .map_err(display)?;
        peer.join_welcome(welcomes.pop().ok_or("missing welcome")?)
            .await
            .map_err(display)?;
        let mut root = Authority {
            group: hex::encode(group.as_slice()),
            expected: BTreeMap::new(),
        };
        let mut db = Store {
            sql,
            master,
            project,
            account: sender.public_key_hex(),
            generation: 1,
            io: BTreeMap::new(),
        };
        sql.transaction(|| {
            sql.exec("INSERT INTO probe_head VALUES (1, ?, 1, 0)", vec![db.account.as_str().into()]).map_err(display)?;
            let journal = db.save_protocol(&mut root, 1, &sender, MlsIndex::default(), &[])?;
            db.put(&mut root, "fixture-peer", 1, &json!({"account": peer.public_key_hex(), "document": peer.storage().to_document().map_err(display)?}))?;
            db.put(&mut root, "prepared/welcome", 1, &journal[0])?;
            db.put(&mut root, "protocol-group/unselected", 1, &"x".repeat(32_768))?;
            db.activate(0, &root)
        })?;
        return Ok(json!({"revision": 1, "trace": db.io}));
    }
    let rows = sql
        .exec(
            "SELECT account, generation, revision FROM probe_head WHERE id=1",
            None,
        )
        .map_err(display)?
        .raw()
        .next()
        .transpose()
        .map_err(display)?
        .ok_or("missing active generation")?;
    let SqlStorageValue::String(account) = &rows[0] else {
        return Err("account invalid".into());
    };
    let mut db = Store {
        sql,
        master,
        project,
        account: account.clone(),
        generation: sql_i64(&rows[1])?.try_into().map_err(display)?,
        io: BTreeMap::new(),
    };
    let revision = sql_i64(&rows[2])?;
    let (version, sealed) = db.raw("authority")?.ok_or("authority missing")?;
    if version != revision {
        return Err("authority is stale".into());
    }
    let mut root: Authority = db.decode("authority", version, &sealed)?;
    if action == "ack" || action == "receipt" {
        let prepared: Value = db.read(&root, "prepared/alert")?;
        let previous: Value = db.read(&root, "receipt/alert")?;
        if prepared["needs_mdk_confirm"] != false || previous["operation"] != "alert" {
            return Err("requires protocol settlement".into());
        }
        let mut result = previous;
        if action == "ack" {
            result["accepted"] = json!(true);
            sql.transaction(|| {
                db.put(&mut root, "receipt/alert", revision + 1, &result)?;
                db.activate(revision, &root)
            })?;
        }
        return Ok(
            json!({"receipt": result, "preparedDigest": hex::encode(Sha256::digest(serde_json::to_vec(&prepared).map_err(display)?)), "trace": db.io}),
        );
    }
    if action == "faults" {
        return negative_cases(db, &root, revision, &sealed);
    }
    if action == "peer" {
        let peer: Value = db.read(&root, "fixture-peer")?;
        let prepared: Value = db.read(&root, "prepared/alert")?;
        let document = serde_json::from_value(peer["document"].clone()).map_err(display)?;
        let storage = ProbeStorage::from_document(document).map_err(display)?;
        let peer = Session::open_probe(
            storage,
            peer["account"].as_str().ok_or("fixture peer is missing")?,
        )
        .map_err(display)?;
        let message = serde_json::from_value(prepared["message"].clone()).map_err(display)?;
        let texts = peer.ingest(message).await.map_err(display)?;
        return Ok(json!({"received": texts == ["synthetic notification"], "trace": db.io}));
    }
    if action == "update_receipt" {
        let receipt: Value = db.read(&root, "receipt/update")?;
        return Ok(json!({"receipt": receipt, "trace": db.io}));
    }
    if matches!(action, "update_stage" | "update_confirm" | "update_abort") {
        return update(&mut db, &mut root, revision, action).await;
    }
    let (session, mut index, before) = db.hydrate(&root)?;
    let group = GroupId::new(hex::decode(&root.group).map_err(display)?);
    let epoch = session.epoch(&group).map_err(display)?;
    if action == "read" {
        return Ok(
            json!({"epoch": epoch, "revision": revision, "trace": db.io, "mlsEntries": before.len()}),
        );
    }
    if action != "send" && action != "interrupt" {
        return Err("unknown qualification action".into());
    }
    let outer = MessageId::new(vec![8; 32]);
    let aborted = MessageId::new(vec![9; 32]);
    let hooks = Arc::new(AtomicUsize::new(0));
    session
        .storage()
        .with_transaction(|store| -> cgka_traits::StorageResult<()> {
            store.put_ingress_dedup_marker(&outer)?;
            let count = hooks.clone();
            store.after_commit(Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            }));
            let rollback: cgka_traits::StorageResult<()> =
                store.with_group_savepoint(&group, "probe", |nested| {
                    nested.put_ingress_dedup_marker(&aborted)?;
                    let count = hooks.clone();
                    nested.after_commit(Box::new(move || {
                        count.fetch_add(100, Ordering::SeqCst);
                    }));
                    Err(cgka_traits::StorageError::Backend(
                        "force inner rollback".into(),
                    ))
                });
            if rollback.is_ok() || store.has_ingress_dedup_marker(&aborted)? {
                return Err(cgka_traits::StorageError::Backend(
                    "nested rollback leaked".into(),
                ));
            }
            Ok(())
        })
        .map_err(display)?;
    if !session
        .storage()
        .has_ingress_dedup_marker(&outer)
        .map_err(display)?
    {
        return Err("outer commit lost".into());
    }
    if hooks.load(Ordering::SeqCst) != 0 {
        return Err("hook fired before durable commit".into());
    }
    let _message = session
        .send_chat("alert", &group, "synthetic notification")
        .await
        .map_err(display)?;
    let mutation = sql.transaction(|| {
        let journal = db.save_protocol(
            &mut root,
            revision + 1,
            &session,
            std::mem::take(&mut index),
            &before,
        )?;
        let prepared = journal
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["alert_id"] == "alert"))
            .ok_or("prepared alert missing")?;
        db.put(&mut root, "prepared/alert", revision + 1, prepared)?;
        db.put(
            &mut root,
            "receipt/alert",
            revision + 1,
            &json!({"operation": "alert", "accepted": false}),
        )?;
        if action == "interrupt" {
            return Err("injected transaction abort".into());
        }
        db.activate(revision, &root)
    });
    if action == "interrupt"
        && mutation.as_ref().err().map(String::as_str) == Some("injected transaction abort")
    {
        return Ok(
            json!({"rolledBack": true, "hooksRun": hooks.load(Ordering::SeqCst), "trace": db.io}),
        );
    }
    mutation?;
    for hook in session.take_commit_hooks() {
        hook();
    }
    let changed = db.io.get("mls-item").map_or(0, |stats| stats.rows_written);
    Ok(
        json!({"revision": revision + 1, "trace": db.io, "mlsChanged": changed > 0, "hooksRun": hooks.load(Ordering::SeqCst)}),
    )
}

async fn update(
    db: &mut Store<'_>,
    root: &mut Authority,
    rev: i64,
    action: &str,
) -> Fallible<Value> {
    let (session, mut index, before) = db.hydrate(root)?;
    let group = GroupId::new(hex::decode(&root.group).map_err(display)?);
    let epoch = session.epoch(&group).map_err(display)?;
    let stage = action == "update_stage";
    if stage {
        session
            .self_update("update", &group)
            .await
            .map_err(display)?;
    } else {
        session.confirm("update").await.map_err(display)?;
    }
    let next_epoch = session.epoch(&group).map_err(display)?;
    let mutation = db.sql.transaction(|| {
        let journal =
            db.save_protocol(root, rev + 1, &session, std::mem::take(&mut index), &before)?;
        let row = journal
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["alert_id"] == "update"))
            .ok_or("update preparation missing")?;
        if stage {
            db.put(root, "prepared/update", rev + 1, row)?;
        }
        db.put(
            root,
            "receipt/update",
            rev + 1,
            &json!({"accepted": !stage, "pendingRef": row["pending_ref"]}),
        )?;
        if action == "update_abort" {
            return Err("injected update abort".into());
        }
        db.activate(rev, root)
    });
    if action == "update_abort"
        && mutation.as_ref().err().map(String::as_str) == Some("injected update abort")
    {
        return Ok(json!({"rolledBack": true}));
    }
    mutation?;
    for hook in session.take_commit_hooks() {
        hook();
    }
    Ok(json!({"epochBefore": epoch, "epochAfter": next_epoch, "revision": rev + 1, "trace": db.io}))
}

fn negative_cases(mut db: Store<'_>, root: &Authority, rev: i64, sealed: &[u8]) -> Fallible<Value> {
    let path = "receipt/alert";
    let (point, original) = db.raw(path)?.ok_or("fixture not prepared")?;
    let check = |db: &mut Store<'_>, mode| -> Fallible<bool> {
        let (changed_rev, changed_blob) = match mode {
            "stale" => db
                .encode(path, point - 1, &false)
                .map(|(blob, _)| (point - 1, blob))?,
            "substituted" => db.raw("prepared/alert")?.ok_or("fixture not prepared")?,
            "metadata" => (point + 1, original.clone()),
            "tampered" => {
                let mut bytes = original.clone();
                bytes[16] ^= 1;
                (point, bytes)
            }
            "missing" => (0, Vec::new()),
            _ => return Err("unknown test".into()),
        };
        let mut detected = false;
        let result = db.sql.transaction(|| {
            if mode == "missing" {
                db.sql
                    .exec("DELETE FROM probe_record WHERE name=?", vec![path.into()])
                    .map_err(display)?;
            } else {
                db.sql
                    .exec(
                        "UPDATE probe_record SET revision=?, sealed=? WHERE name=?",
                        vec![changed_rev.into(), changed_blob.clone().into(), path.into()],
                    )
                    .map_err(display)?;
            }
            detected = db.read::<Value>(root, path).is_err();
            Err("restore test fixture".into())
        });
        if result.as_ref().err().map(String::as_str) != Some("restore test fixture") {
            result?;
        }
        Ok(detected)
    };
    let tests = ["stale", "substituted", "metadata", "tampered", "missing"]
        .into_iter()
        .map(|case| check(&mut db, case).map(|result| (case, result)))
        .collect::<Fallible<BTreeMap<_, _>>>()?;
    let absent = "receipt/absent";
    let root_missing_record = db.maybe_read::<Value>(root, absent)?.is_none();
    let mut orphan = false;
    let mut bounded = false;
    let rollback = db.sql.transaction(|| {
        db.write(absent, point, &false)?;
        orphan = db.maybe_read::<Value>(root, absent).err().as_deref()
            == Some("unreferenced record at requested identity");
        db.sql
            .exec(
                "UPDATE probe_record SET sealed = zeroblob(?) WHERE name = ?",
                vec![((LIMIT + 31) as i64).into(), path.into()],
            )
            .map_err(display)?;
        bounded = db.raw(path).err().as_deref() == Some("sql blob is malformed");
        Err("restore bounds fixture".into())
    });
    if rollback.as_ref().err().map(String::as_str) != Some("restore bounds fixture") {
        rollback?;
    }
    let stale_writer = db
        .sql
        .transaction(|| db.activate(rev - 1, root))
        .err()
        .as_deref()
        == Some("stale authority writer");
    db.decode::<Value>(path, point, &original)?;
    db.decode::<Authority>("authority", rev, sealed)?;
    let original_account = std::mem::replace(&mut db.account, "00".repeat(32));
    let cross_account = db.decode::<Value>(path, point, &original).is_err();
    db.account = original_account;
    let project = std::mem::replace(&mut db.project, "other-project");
    let cross_project = db.decode::<Authority>("authority", rev, sealed).is_err();
    db.project = project;
    let wrong_family = db.decode::<Value>("other/alert", point, &original).is_err();
    let wrong_identity = db
        .decode::<Value>("receipt/other", point, &original)
        .is_err();
    let wrong_revision = db.decode::<Value>(path, point + 1, &original).is_err();
    let mut invalid_format = original.clone();
    invalid_format[0] += 1;
    let wrong_format = db.decode::<Value>(path, point, &invalid_format).is_err();
    db.generation += 1;
    let wrong_generation = db.decode::<Authority>("authority", rev, sealed).is_err();
    db.generation -= 1;
    // Persist one staged-generation row without its required sibling. An
    // authenticated staged pointer is not a promotion until completeness holds.
    let staged_ciphertext = db.sql.transaction(|| {
        db.generation += 1;
        let staged = db.write("staged/receipt", rev + 1, &true)?;
        db.write("staged/manifest", rev + 1, &staged)?;
        db.generation -= 1;
        Ok(())
    });
    staged_ciphertext?;
    let (version, row) = db.raw("staged/manifest")?.ok_or("stage did not persist")?;
    db.generation += 1;
    let staged: Pointer = db.decode("staged/manifest", version, &row)?;
    db.read_point::<Value>(&staged, "staged/receipt")?;
    let missing_required_sibling = db
        .read_point::<Value>(&staged, "staged/required-sibling")
        .is_err();
    db.generation -= 1;
    let incomplete =
        missing_required_sibling && db.decode::<Authority>("authority", rev, sealed).is_ok();
    Ok(
        json!({"rows": tests, "expectedAbsence": root_missing_record, "orphan": orphan,
        "boundedBlob": bounded, "incompleteGeneration": incomplete, "wrongGeneration": wrong_generation,
        "wrongFamily": wrong_family, "wrongIdentity": wrong_identity, "wrongFormat": wrong_format,
        "wrongRevision": wrong_revision, "crossAccount": cross_account, "crossProject": cross_project,
        "staleWriter": stale_writer}),
    )
}
