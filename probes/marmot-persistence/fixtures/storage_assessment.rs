use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::time::Instant;

use cgka_traits::{GroupId, KeyPackageSource, MessageId};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use marmot_worker_interop::OfficialRecipient;
use marmot_worker_runtime::Session;
use mdk_do_storage::{stamp_tombstone, Document, SealBinding};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const KEY: [u8; 32] = [41; 32];
const PROJECT: &str = "storage-assessment";
const RELAY: &str = "wss://relay.example";
const CAP: usize = 1_500_000;

fn bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}
fn document(session: &Session) -> Document {
    session.storage().to_document().unwrap()
}
fn as_json(session: &Session) -> Value {
    serde_json::to_value(document(session)).unwrap()
}
fn compressed(plain: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(plain, 3)
}
fn read_time(f: impl FnMut()) -> (f64, f64) {
    sample(35, f)
}
fn sample(n: usize, mut f: impl FnMut()) -> (f64, f64) {
    let mut times = Vec::new();
    for _ in 0..n {
        let start = Instant::now();
        f();
        times.push(start.elapsed().as_secs_f64() * 1_000.0);
    }
    times.sort_by(f64::total_cmp);
    (times[n / 2], times[(95 * n).div_ceil(100) - 1])
}

fn measure(label: &str, session: &Session) -> usize {
    let doc = document(session);
    let plain = serde_json::to_vec(&doc).unwrap().len();
    let account = session.public_key_hex();
    let binding = SealBinding {
        project_id: PROJECT,
        account_hex: &account,
    };
    let sealed = mdk_do_storage::seal(&KEY, binding, &doc).unwrap();
    let v = serde_json::to_value(doc).unwrap();
    let s = &v["state"];
    let count = |k: &str| s[k].as_array().unwrap().len();
    println!(
        "{label},{plain},{},{},{},{},{},{},{},{},{}",
        sealed.len(),
        count("groups"),
        count("messages"),
        count("mls"),
        count("processed"),
        count("journal"),
        count("snapshots"),
        count("checkpoints"),
        s["tombstone_high_water"].as_u64().unwrap()
    );
    sealed.len()
}

async fn peer_group(
    sender: &Session,
    peers: &[OfficialRecipient],
    name: &str,
    source: Option<&str>,
) -> GroupId {
    let mut packages = Vec::new();
    for (i, peer) in peers.iter().enumerate() {
        let mut package = peer.fresh_key_package().await.unwrap();
        package.source = Some(KeyPackageSource {
            event_id: MessageId::new(Sha256::digest(format!("{name}:{i}")).to_vec()),
        });
        packages.push(package);
    }
    let id = format!("welcome-{name}");
    let (group, welcomes) = sender
        .create_conversation(
            &id,
            name,
            packages,
            vec![RELAY.into()],
            source.map(|group| (name, group)),
        )
        .await
        .unwrap();
    for (peer, welcome) in peers.iter().zip(welcomes) {
        assert_eq!(peer.join_welcome(welcome).await.unwrap(), group);
    }
    sender.note_publication(&id, true).await.unwrap();
    group
}

fn text(index: usize) -> String {
    let mut text = format!("Synthetic alert {index:05} ");
    for block in 0..4 {
        text.push_str(&hex::encode(Sha256::digest(format!(
            "body-{index}-{block}"
        ))));
    }
    text
}

fn reconnect(session: Session) -> Session {
    let pubkey = session.public_key_hex();
    let sealed = session.seal(&KEY, PROJECT).unwrap();
    drop(session);
    Session::open(&KEY, PROJECT, &pubkey, &sealed).unwrap()
}

// Mirrors history row and bucket encoding and counts in the harness only.
#[derive(Default)]
struct History {
    buckets: BTreeMap<u8, BTreeMap<String, String>>,
    rows: usize,
    row_bytes: usize,
}
impl History {
    fn commit(&mut self, session: &Session) {
        let mut manifest = session
            .storage()
            .history_manifest()
            .unwrap()
            .unwrap_or_default();
        manifest.revision += 1;
        manifest.writer = "00000000000000000000000000000000".into();
        for stone in session.storage().take_pending_tombstones().unwrap() {
            let stone = stamp_tombstone(
                stone,
                &KEY,
                PROJECT,
                &session.public_key_hex(),
                manifest.revision,
                &manifest.writer,
            )
            .unwrap();
            let id = stone.alert_id.clone();
            let bucket = Sha256::digest(id.as_bytes())[0];
            let encoded = serde_json::to_vec(&stone).unwrap();
            self.rows += 1;
            self.row_bytes += encoded.len();
            let entries = self.buckets.entry(bucket).or_default();
            entries.insert(id, hex::encode(Sha256::digest(&encoded)));
            manifest.buckets.insert(
                bucket,
                hex::encode(Sha256::digest(serde_json::to_vec(entries).unwrap())),
            );
        }
        session.storage().set_history_manifest(manifest).unwrap();
    }
}

fn breakdown(v: &Value) {
    let categories = [
        ("MLS live", "mls"),
        ("messages", "messages"),
        ("replay", "processed ingress"),
        ("checkpoints", "checkpoints snapshots"),
        ("publications", "journal"),
        ("push sync", "wakes server_relays observed_leaves sync_cursors"),
        ("history index metadata", "history_manifest operation_tombstones tombstone_high_water"),
        ("pending protocol", "queued own_commits changes fanouts leaves disband_requests disband_candidates welcomes expectations passes deferred pending_events authorities obligations evolutions transport_fanouts"),
        ("identity group epochs and configuration", "groups rosters key_package_lifecycle account_secret_hex floors binding signers history_keys admissions forgotten routes features policies markers group_maintenance periodic tombstones pending_high_water roster_next revision"),
    ];
    let full = bytes(v).len();
    let before = compressed(&bytes(v)).len();
    let mut seen = BTreeSet::new();
    for (name, keys) in categories {
        let mut rest = v.clone();
        let mut only = serde_json::Map::new();
        for k in keys.split_whitespace() {
            assert!(seen.insert(k));
            let value = rest["state"].as_object_mut().unwrap().remove(k).unwrap();
            only.insert(k.into(), value);
        }
        let plain = bytes(&rest).len();
        let removed = compressed(&bytes(&rest)).len();
        println!(
            "category,{name},{},{},{}",
            full - plain,
            before as isize - removed as isize,
            compressed(&bytes(&Value::Object(only))).len() + 34
        );
    }
    assert_eq!(seen.len(), v["state"].as_object().unwrap().len());
}

fn aead() -> ChaCha20Poly1305 {
    ChaCha20Poly1305::new_from_slice(&KEY).unwrap()
}
fn record(key: &str, plain: &[u8], compress: bool) -> Vec<u8> {
    let payload = if compress {
        compressed(plain)
    } else {
        plain.to_vec()
    };
    let mut nonce = [0; 12];
    getrandom::getrandom(&mut nonce).unwrap();
    let encrypted = aead()
        .encrypt(
            &Nonce::from(nonce),
            Payload {
                msg: &payload,
                aad: key.as_bytes(),
            },
        )
        .unwrap();
    let mut bytes = b"MOCKv1".to_vec();
    bytes.extend_from_slice(&nonce);
    bytes.extend_from_slice(&encrypted);
    bytes
}
fn unrecord(key: &str, sealed: &[u8]) -> Vec<u8> {
    let nonce = Nonce::try_from(&sealed[6..18]).unwrap();
    let zipped = aead()
        .decrypt(
            &nonce,
            Payload {
                msg: &sealed[18..],
                aad: key.as_bytes(),
            },
        )
        .unwrap();
    miniz_oxide::inflate::decompress_to_vec_zlib(&zipped).unwrap()
}

fn sqlite_compare(path: &str, snapshot: &[u8], v: &Value) {
    let journal = &v["state"]["journal"];
    let last = journal.as_array().unwrap().last().unwrap().clone();
    let old_phase = last["push_phase"].as_str().unwrap();
    let id = last["alert_id"].as_str().unwrap();
    let mut changed = last.clone();
    changed["push_phase"] = json!("expired");
    let single = record(id, &bytes(&changed), true);
    let metadata = record("metadata", &bytes(&json!({"revision": 1234})), true);
    let mut updated_journal = journal.clone();
    *updated_journal.as_array_mut().unwrap().last_mut().unwrap() = changed;
    let section = record("journal", &bytes(&updated_journal), true);
    println!("ack_logical,snapshot,1,{}", snapshot.len());
    println!("ack_logical,section,2,{}", section.len() + metadata.len());
    println!("ack_logical,records,2,{}", single.len() + metadata.len());
    let enc_rows: usize = journal
        .as_array()
        .unwrap()
        .iter()
        .map(|row| record(row["alert_id"].as_str().unwrap(), &bytes(row), true).len())
        .sum();
    println!("journal_layout,{},{}", section.len(), enc_rows);

    let conn = Connection::open(path).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS state (k TEXT PRIMARY KEY, b BLOB NOT NULL); DELETE FROM state;").unwrap();
    let put = "INSERT INTO state VALUES (?1,?2) ON CONFLICT(k) DO UPDATE SET b=excluded.b";
    let initial = record(id, &bytes(&last), true);
    conn.execute(put, params![id, initial]).unwrap();
    conn.execute(put, params!["meta", 0]).unwrap();
    let mut conn = conn;
    let restore_check = conn.transaction().unwrap();
    restore_check.execute(put, params![id, single]).unwrap();
    restore_check.execute(put, params!["meta", 1]).unwrap();
    drop(restore_check);
    drop(conn);
    let mut conn = Connection::open(path).unwrap();
    let saved: Vec<u8> = conn
        .query_row("SELECT b FROM state WHERE k=?1", [id], |row| row.get(0))
        .unwrap();
    let saved: Value = serde_json::from_slice(&unrecord(id, &saved)).unwrap();
    assert_eq!(saved["push_phase"], old_phase);
    let meta: i64 = conn
        .query_row("SELECT b FROM state WHERE k='meta'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(meta, 0);
    let tx = conn.transaction().unwrap();
    tx.execute(put, params![id, single]).unwrap();
    tx.execute(put, params!["meta", 1]).unwrap();
    tx.commit().unwrap();
    drop(conn);
    let mut conn = Connection::open(path).unwrap();
    let saved: Vec<u8> = conn
        .query_row("SELECT b FROM state WHERE k=?1", [id], |row| row.get(0))
        .unwrap();
    let saved: Value = serde_json::from_slice(&unrecord(id, &saved)).unwrap();
    assert_eq!(saved["push_phase"], "expired");
    let meta: i64 = conn
        .query_row("SELECT b FROM state WHERE k='meta'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(meta, 1);
    let mut bad = single.clone();
    bad[30] ^= 1;
    assert!(aead()
        .decrypt(
            &Nonce::try_from(&bad[6..18]).unwrap(),
            Payload {
                msg: &bad[18..],
                aad: id.as_bytes()
            }
        )
        .is_err());

    for (name, data) in [
        ("snapshot", snapshot),
        ("section", &section),
        ("record", &single),
    ] {
        let mut rev = 2u8;
        let mut variants = (0..35)
            .map(|_| record(name, data, false))
            .collect::<Vec<_>>()
            .into_iter();
        let result = sample(35, || {
            let tx = conn.transaction().unwrap();
            // The test pins write sizes and gives every simulated ciphertext a fresh
            // nonce. Omit the synthetic outer header so payload size stays constant.
            let variant = variants.next().unwrap();
            tx.execute(put, params![name, &variant[34..]]).unwrap();
            if name != "snapshot" {
                let fresh = record("metadata", &bytes(&json!({"revision": rev})), true);
                tx.execute(put, params!["meta", fresh]).unwrap();
            }
            tx.commit().unwrap();
            rev += 1;
        });
        println!("sqlite_cached_write,{name},{:.4},{:.4}", result.0, result.1);
    }
    println!("recovery,sqlite abort and reopen,commit and reopen,corrupt record rejected");
}

fn timing(s: &Session, v: &Value, out: &str) {
    let doc = document(s);
    let pubkey = s.public_key_hex();
    let sealed = s.seal(&KEY, PROJECT).unwrap();
    let d = serde_json::to_vec(&doc).unwrap();
    let zip = compressed(&d);
    let payload = || Payload {
        msg: &zip,
        aad: b"bench",
    };
    let nonce = Nonce::from([0; 12]);
    let c = aead().encrypt(&nonce, payload()).unwrap();
    let run = |name, (median, p95)| println!("time,{name},{median:.4},{p95:.4}");
    run(
        "export",
        read_time(|| {
            black_box(document(s));
        }),
    );
    run(
        "json_encode",
        read_time(|| {
            black_box(serde_json::to_vec(&doc).unwrap());
        }),
    );
    run(
        "json_decode",
        read_time(|| {
            black_box(serde_json::from_slice::<Document>(&d).unwrap());
        }),
    );
    run(
        "deflate",
        read_time(|| {
            black_box(compressed(&d));
        }),
    );
    run(
        "inflate",
        read_time(|| {
            black_box(miniz_oxide::inflate::decompress_to_vec_zlib(&zip).unwrap());
        }),
    );
    run(
        "encrypt",
        read_time(|| {
            black_box(aead().encrypt(&nonce, payload()).unwrap());
        }),
    );
    run(
        "decrypt",
        read_time(|| {
            black_box(
                aead()
                    .decrypt(
                        &nonce,
                        Payload {
                            msg: &c,
                            aad: b"bench",
                        },
                    )
                    .unwrap(),
            );
        }),
    );
    run(
        "full_seal",
        read_time(|| {
            black_box(s.seal(&KEY, PROJECT).unwrap());
        }),
    );
    run(
        "full_open",
        read_time(|| {
            black_box(Session::open(&KEY, PROJECT, &pubkey, &sealed).unwrap());
        }),
    );
    let packed = rmp_serde::to_vec(&doc).unwrap();
    let mls_raw: usize = v["state"]["mls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| {
            (pair["key_hex"].as_str().unwrap().len() + pair["value_hex"].as_str().unwrap().len())
                / 2
        })
        .sum();
    println!("encoding,json,{},{}", d.len(), sealed.len());
    println!(
        "encoding,msgpack,{},{}",
        packed.len(),
        compressed(&packed).len() + 34
    );
    println!("encoding,live_mls_raw,{mls_raw},n/a");
    let last = v["state"]["journal"].as_array().unwrap().last().unwrap();
    let id = last["alert_id"].as_str().unwrap();
    let serialized = bytes(last);
    let saved = record(id, &serialized, true);
    run(
        "record_seal",
        read_time(|| {
            black_box(record(id, &bytes(last), true));
        }),
    );
    run(
        "record_open",
        read_time(|| {
            black_box(serde_json::from_slice::<Value>(&unrecord(id, &saved)).unwrap());
        }),
    );
    std::fs::write(format!("{out}/snapshot.bin"), &sealed).unwrap();
    std::fs::write(format!("{out}/account.txt"), &pubkey).unwrap();
    std::fs::write(format!("{out}/record.bin"), &saved).unwrap();
    std::fs::write(format!("{out}/record.txt"), id).unwrap();
    sqlite_compare(&format!("{out}/layout.sqlite"), &sealed, v);
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let out = &args[1];
    if args.len() > 2 {
        match args[2].as_str() {
            "snapshot" => {
                let account = std::fs::read_to_string(format!("{out}/account.txt")).unwrap();
                let blob = std::fs::read(format!("{out}/snapshot.bin")).unwrap();
                let s = Session::open(&KEY, PROJECT, &account, &blob).unwrap();
                black_box(s.seal(&KEY, PROJECT).unwrap());
            }
            "record" => {
                let id = std::fs::read_to_string(format!("{out}/record.txt")).unwrap();
                let blob = std::fs::read(format!("{out}/record.bin")).unwrap();
                let row: Value = serde_json::from_slice(&unrecord(&id, &blob)).unwrap();
                black_box(record(&id, &bytes(&row), true));
            }
            _ => unreachable!(),
        }
        return;
    }
    println!(
        "fixture,plain,sealed,groups,messages,MLS,processed,journal,snapshots,checkpoints,retired"
    );
    for n in [1, 4, 16] {
        let sessions: Vec<_> = (0..n).map(|_| Session::generate().unwrap()).collect();
        let mut plain = 0;
        let mut sealed = 0;
        for session in sessions {
            plain += serde_json::to_vec(&document(&session)).unwrap().len();
            sealed += session.seal(&KEY, PROJECT).unwrap().len();
        }
        println!("identities,{n},{plain},{sealed}");
    }
    for count in [1, 3, 7] {
        let sender = Session::generate().unwrap();
        let peers: Vec<_> = (0..count)
            .map(|_| OfficialRecipient::generate().unwrap())
            .collect();
        let extra: Vec<_> = peers
            .iter()
            .skip(1)
            .map(OfficialRecipient::public_key_hex)
            .collect();
        sender
            .configure(PROJECT, &peers[0].public_key_hex(), &extra, false)
            .unwrap();
        peer_group(&sender, &peers, "main", None).await;
        measure(&format!("members-{}", count + 1), &sender);
    }
    let sender = Session::generate().unwrap();
    let peers = vec![OfficialRecipient::generate().unwrap()];
    sender
        .configure(PROJECT, &peers[0].public_key_hex(), &[], false)
        .unwrap();
    let head = peer_group(&sender, &peers, "main", None).await;
    let source = hex::encode(head.as_slice());
    for i in 2..=8 {
        peer_group(&sender, &peers, &format!("group-{i}"), Some(&source)).await;
        if [2, 4, 8].contains(&i) {
            measure(&format!("groups-{i}"), &sender);
        }
    }

    let sender = Session::generate().unwrap();
    let peers = vec![OfficialRecipient::generate().unwrap()];
    sender
        .configure(PROJECT, &peers[0].public_key_hex(), &[], false)
        .unwrap();
    let group = peer_group(&sender, &peers, "main", None).await;
    for i in 1..=12 {
        let id = format!("epoch-{i}");
        sender.self_update(&id, &group).await.unwrap();
        if [1, 6, 12].contains(&i) {
            measure(&format!("epoch-{i}-pending"), &sender);
        }
        sender.confirm(&id).await.unwrap();
        if [1, 3, 6, 12].contains(&i) {
            measure(
                &format!("epoch-{i}-confirmed-{}", sender.epoch(&group).unwrap()),
                &sender,
            );
        }
    }
    for i in 1..=16 {
        sender.fresh_key_package().await.unwrap();
        if [1, 4, 16].contains(&i) {
            measure(&format!("packages-{i}"), &sender);
        }
    }

    let mut sender = Session::generate().unwrap();
    let peers = vec![OfficialRecipient::generate().unwrap()];
    sender
        .configure(PROJECT, &peers[0].public_key_hex(), &[], false)
        .unwrap();
    let group = peer_group(&sender, &peers, "main", None).await;
    sender.storage().enable_incremental_history().unwrap();
    let mut history = History::default();
    history.commit(&sender);
    measure("long-baseline", &sender);
    sender
        .storage()
        .consult_history("alert-0000", None)
        .unwrap();
    let first = sender
        .send_chat("alert-0000", &group, &text(0))
        .await
        .unwrap();
    measure("send-prepared", &sender);
    sender = reconnect(sender);
    assert_eq!(
        sender
            .send_chat("alert-0000", &group, &text(0))
            .await
            .unwrap(),
        first
    );
    assert_eq!(peers[0].ingest(first).await.unwrap(), vec![text(0)]);
    sender.note_publication("alert-0000", true).await.unwrap();
    measure("send-accepted", &sender);
    sender
        .note_push("alert-0000", "not_required", None)
        .unwrap();
    measure("send-terminal", &sender);
    let reply = peers[0].send_chat(&group, &text(1)).await.unwrap();
    assert_eq!(sender.ingest(reply.clone()).await.unwrap(), vec![text(1)]);
    measure("receive-first", &sender);
    sender = reconnect(sender);
    assert!(sender.ingest(reply).await.unwrap().is_empty());
    measure("receive-duplicate-after-restart", &sender);
    sender.storage().enable_incremental_history().unwrap();

    let mut timed = false;
    for i in 1..=1200 {
        let id = format!("alert-{i:04}");
        if i % 2 == 0 {
            sender.storage().consult_history(&id, None).unwrap();
            let encrypted = sender.send_chat(&id, &group, &text(i * 2)).await.unwrap();
            assert_eq!(peers[0].ingest(encrypted).await.unwrap(), vec![text(i * 2)]);
            sender.note_publication(&id, true).await.unwrap();
            sender.note_push(&id, "not_required", None).unwrap();
        } else {
            let reply = peers[0].send_chat(&group, &text(i * 2 + 1)).await.unwrap();
            assert_eq!(sender.ingest(reply).await.unwrap(), vec![text(i * 2 + 1)]);
        }
        history.commit(&sender);
        if [
            20, 64, 126, 200, 300, 400, 500, 600, 700, 800, 900, 1000, 1100, 1200,
        ]
        .contains(&i)
        {
            let n = measure(&format!("long-{i}"), &sender);
            if n > 1_100_000 && n < CAP && !timed {
                let v = as_json(&sender);
                breakdown(&v);
                timing(&sender, &v, out);
                println!(
                    "cold_history,{},{},{}",
                    history.rows,
                    history.row_bytes,
                    history
                        .buckets
                        .values()
                        .map(|m| serde_json::to_vec(m).unwrap().len())
                        .sum::<usize>()
                );
                let copy = reconnect(sender);
                measure("after-restart", &copy);
                // Counterfactual upper bound. Only the JSON copy has messages removed.
                let mut retained = v;
                let rows = retained["state"]["messages"].as_array_mut().unwrap();
                if rows.len() > 64 {
                    rows.drain(..rows.len() - 64);
                }
                println!(
                    "retention_counterfactual,64,{},{}",
                    bytes(&retained).len(),
                    compressed(&bytes(&retained)).len() + 34
                );
                sender = copy;
                sender.storage().enable_incremental_history().unwrap();
                timed = true;
            }
            if n > CAP {
                println!("over_app_guardrail,{i},{n}");
                break;
            }
        }
    }

    let sender = Session::generate().unwrap();
    let peers = vec![OfficialRecipient::generate().unwrap()];
    sender
        .configure(PROJECT, &peers[0].public_key_hex(), &[], false)
        .unwrap();
    let group = peer_group(&sender, &peers, "main", None).await;
    for i in 1..=128 {
        match sender
            .send_chat(&format!("pending-{i}"), &group, &text(i))
            .await
        {
            Ok(_) if [1, 32, 63, 64, 96, 127].contains(&i) => {
                measure(&format!("pending-{i}"), &sender);
            }
            Ok(_) => {}
            Err(error) => {
                println!("pending_rejected,{i},{error}");
                break;
            }
        }
    }
}
