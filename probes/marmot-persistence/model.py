#!/usr/bin/env python3
"""Deterministic native SQLite cost and lifecycle model. Creates only scratch files."""

import argparse
import hashlib
import hmac
import json
import resource
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time
import zlib
from pathlib import Path

MODEL_KEY = b"watchdog synthetic history model only"
LEAF_RECORDS = 128
CLEANUP_ROWS = 64
ACK_SAMPLES = 48


def encode(value):
    return json.dumps(value, separators=(",", ":"), sort_keys=True).encode()


def digest(value):
    return hashlib.sha256(value).hexdigest()


def authenticate(value):
    return hmac.digest(MODEL_KEY, value, "sha256")


def timings(samples):
    ordered = sorted(samples)
    return {
        "p50_ms": round(statistics.median(ordered), 3),
        "p95_ms": round(ordered[(95 * len(ordered) + 99) // 100 - 1], 3),
    }


def elapsed(started):
    return (time.perf_counter_ns() - started) / 1e6


def open_db(path):
    db = sqlite3.connect(path)
    db.execute("PRAGMA journal_mode=WAL")
    db.execute("PRAGMA synchronous=FULL")
    return db


def sizes(db):
    page = db.execute("PRAGMA page_size").fetchone()[0]
    count = db.execute("PRAGMA page_count").fetchone()[0]
    free = db.execute("PRAGMA freelist_count").fetchone()[0]
    return {"main_page_bytes": page * count, "reusable_bytes": page * free,
            "allocated_page_bytes": page * (count - free)}


def noise(kind, index, length):
    return hashlib.shake_256(f"fixture/{kind}/{index}".encode()).digest(length).hex()


def populate_layout(path, layout, exchanges, groups, identities):
    db = open_db(path)
    db.executescript("""
        CREATE TABLE kv(k TEXT PRIMARY KEY, value BLOB NOT NULL);
        CREATE TABLE messages(group_id INTEGER, epoch INTEGER, id INTEGER,
            payload BLOB NOT NULL, PRIMARY KEY(group_id, epoch, id));
        CREATE TABLE replay(id INTEGER PRIMARY KEY);
    """)
    history = [
        {"id": i, "group": i % groups, "epoch": (i // groups) // 128,
         "payload": noise("message", i, 480)}
        for i in range(exchanges)
    ]
    state = [
        {"group": i, "owner": i % identities, "provider": noise("group", i, 4096)}
        for i in range(groups)
    ]
    journal = [
        {"id": i, "status": "prepared", "payload": noise("publication", i, 1936)}
        for i in range(64)
    ]
    doc = {"messages": history, "groups": state, "journal": journal, "revision": 0}
    aggregate_plain = len(encode(doc))

    def store(key, value):
        db.execute("INSERT INTO kv VALUES (?, ?)", (key, zlib.compress(encode(value), 3)))

    if layout == "snapshot":
        store("account", doc)
    elif layout == "journal":
        store("protocol", {"messages": history, "groups": state})
        store("journal", journal)
        store("revision", 0)
    else:
        store("revision", 0)
        for row in journal:
            store(f"publication:{row['id']}", row)
        if layout == "records":
            store("protocol", {"messages": history, "groups": state})
        else:
            for info in state:
                store(f"group:{info['group']}", info)
            db.executemany("INSERT INTO messages VALUES (?,?,?,?)", [
                (row["group"], row["epoch"], row["id"], zlib.compress(encode(row), 3))
                for row in history
            ])
            db.executemany("INSERT INTO replay VALUES (?)", [(i,) for i in range(exchanges)])

    db.commit()
    result = db.execute(
        "SELECT SUM(length(value) + 34), COUNT(*) FROM kv"
    ).fetchone()
    message_payload = db.execute(
        "SELECT COALESCE(SUM(length(payload) + 34),0), COUNT(*) FROM messages"
    ).fetchone()
    stats = {
        "fixture_plain_account_bytes": aggregate_plain,
        "modeled_sealed_payload_bytes": result[0] + message_payload[0],
        "stored_payload_rows": result[1] + message_payload[1],
        **sizes(db),
    }
    db.close()
    return stats


def rss_bytes():
    amount = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    return amount if sys.platform == "darwin" else amount * 1024


def layout_probe(path, layout):
    whole = layout == "snapshot"
    journal = layout == "journal"
    db = open_db(path)

    def read(key):
        payload = db.execute("SELECT value FROM kv WHERE k = ?", (key,)).fetchone()[0]
        return json.loads(zlib.decompress(payload)), len(payload) + 34

    def write(key, value):
        payload = zlib.compress(encode(value), 3)
        db.execute("UPDATE kv SET value = ? WHERE k = ?", (payload, key))
        return len(payload) + 34

    key = "account" if whole else "journal" if journal else "publication:0"
    started = time.perf_counter_ns()
    read(key)
    cold = elapsed(started)
    cold_rss = rss_bytes()
    samples = []
    for attempt in range(ACK_SAMPLES):
        started = time.perf_counter_ns()
        with db:
            value, read_bytes = read(key)
            operation = value["journal"][0] if whole else value[0] if journal else value
            operation["status"] = "accepted"
            operation["attempt"] = attempt
            if whole:
                value["revision"] = attempt + 1
            write_bytes = write(key, value)
            if not whole:
                _, metadata_bytes = read("revision")
                read_bytes += metadata_bytes
                write_bytes += write("revision", attempt + 1)
        samples.append(elapsed(started))
    warm_rss = rss_bytes()

    scoped = None
    if layout == "granular":
        started = time.perf_counter_ns()
        meta, meta_bytes = read("group:0")
        rows = list(db.execute("""
            SELECT payload FROM messages WHERE group_id=0
            ORDER BY epoch DESC, id DESC LIMIT 32
        """))
        for payload, in rows:
            json.loads(zlib.decompress(payload))
        scoped = {"group_rows_read": 1 + len(rows),
                  "modeled_read_bytes": meta_bytes + sum(len(row[0]) + 34 for row in rows),
                  "read_ms": round(elapsed(started), 3)}
        # A dirty group/provider record, one new message, and its replay fact
        # commit together. The bounded read above is a cost model, not an MDK rule.
        started = time.perf_counter_ns()
        message = zlib.compress(encode({"fixture": noise("new", 0, 480)}), 3)
        with db:
            meta["generation"] = 1
            group_write = write("group:0", meta)
            db.execute("INSERT INTO messages VALUES (0, 999, 10000000, ?)", (message,))
            db.execute("INSERT INTO replay VALUES (10000000)")
        scoped.update(group_rows_written=3, modeled_write_bytes=group_write + len(message) + 42,
                      commit_ms=round(elapsed(started), 3))
    db.close()

    started = time.perf_counter_ns()
    db = open_db(path)
    value, _ = read(key)
    operation = value["journal"][0] if whole else value[0] if journal else value
    assert operation["attempt"] == ACK_SAMPLES - 1
    recovery = elapsed(started)
    db.close()
    return {
        "cold_read_ms": round(cold, 3), "cold_peak_rss_bytes": cold_rss,
        "warm_peak_rss_bytes": warm_rss, "ack": timings(samples),
        "ack_modeled_read_bytes": read_bytes, "ack_modeled_write_bytes": write_bytes,
        "ack_sql_data_rows_written": 1 if whole else 2,
        "reopen_and_verify_ms": round(recovery, 3), "scoped_group_model": scoped,
    }


class IntegrityError(Exception):
    """The model did not obtain trustworthy presence or absence."""


class PrefixHistory:
    """Adaptive authenticated prefix pages. This model never drops identities."""

    def __init__(self, path):
        self.db = open_db(path)
        self.db.executescript("""
            CREATE TABLE IF NOT EXISTS nodes(prefix TEXT PRIMARY KEY, body BLOB);
            CREATE TABLE IF NOT EXISTS facts(id TEXT PRIMARY KEY, value BLOB, tag BLOB);
            CREATE TABLE IF NOT EXISTS head(id INTEGER PRIMARY KEY, root TEXT, mac BLOB);
        """)
        if not self.db.execute("SELECT 1 FROM head WHERE id=1").fetchone():
            if self.db.execute("SELECT 1 FROM facts LIMIT 1").fetchone() or self.db.execute(
                "SELECT 1 FROM nodes LIMIT 1"
            ).fetchone():
                raise IntegrityError("missing head")
            self.publish(self.save_node("", "leaf", {}))
            self.db.commit()
        self.pages, self.written = 0, 0

    def save_node(self, prefix, kind, entries):
        data = encode([prefix, kind, entries])
        self.db.execute("INSERT OR REPLACE INTO nodes VALUES (?, ?)", (prefix, data))
        self.written = getattr(self, "written", 0) + len(data)
        return digest(data)

    def publish(self, root):
        mac = authenticate(b"fixture/account/history-v1/" + root.encode())
        self.db.execute("INSERT OR REPLACE INTO head VALUES (1, ?, ?)", (root, mac))

    def root(self):
        row = self.db.execute("SELECT root,mac FROM head WHERE id=1").fetchone()
        if row is None or not hmac.compare_digest(
            row[1], authenticate(b"fixture/account/history-v1/" + row[0].encode())
        ):
            raise IntegrityError("head")
        return row[0]

    def read_node(self, prefix, expected):
        row = self.db.execute("SELECT body FROM nodes WHERE prefix=?", (prefix,)).fetchone()
        self.pages += 1
        if row is None or digest(row[0]) != expected:
            raise IntegrityError("node")
        saved_prefix, kind, entries = json.loads(row[0])
        if saved_prefix != prefix or kind not in {"leaf", "branch"}:
            raise IntegrityError("node shape")
        return kind, entries

    def expected_fact(self, op_id):
        route = digest(op_id.encode())
        prefix = ""
        expected = self.root()
        while True:
            kind, entries = self.read_node(prefix, expected)
            if kind == "leaf":
                return entries.get(op_id)
            nibble = route[len(prefix)]
            expected = entries.get(nibble)
            if expected is None:
                return None
            prefix += nibble

    def lookup(self, op_id):
        self.pages = 0
        expected = self.expected_fact(op_id)
        row = self.db.execute("SELECT value,tag FROM facts WHERE id=?", (op_id,)).fetchone()
        if expected is None and row is None:
            return None
        if expected is None or row is None or digest(row[0] + row[1]) != expected:
            raise IntegrityError("fact mismatch")
        if not hmac.compare_digest(row[1], authenticate(encode([op_id, row[0].decode()]))):
            raise IntegrityError("fact MAC")
        return row[0]

    def place_leaf(self, prefix, entries):
        if len(entries) <= LEAF_RECORDS:
            return self.save_node(prefix, "leaf", entries)
        if len(prefix) == 64:
            raise IntegrityError("fixture prefix limit")
        split = {}
        for op_id, commitment in entries.items():
            nibble = digest(op_id.encode())[len(prefix)]
            split.setdefault(nibble, {})[op_id] = commitment
        children = {suffix: self.place_leaf(prefix + suffix, child)
                    for suffix, child in split.items()}
        return self.save_node(prefix, "branch", children)

    def update(self, prefix, expected, route, op_id, commitment):
        if expected is None:
            return self.place_leaf(prefix, {op_id: commitment})
        kind, entries = self.read_node(prefix, expected)
        if kind == "leaf":
            entries[op_id] = commitment
            return self.place_leaf(prefix, entries)
        nibble = route[len(prefix)]
        entries[nibble] = self.update(prefix + nibble, entries.get(nibble), route, op_id, commitment)
        return self.save_node(prefix, kind, entries)

    def insert(self, op_id, payload):
        if self.lookup(op_id) is not None:
            raise ValueError("identity already retired")
        value = encode(payload)
        tag = authenticate(encode([op_id, value.decode()]))
        self.db.execute("INSERT INTO facts VALUES (?,?,?)", (op_id, value, tag))
        self.publish(self.update("", self.root(), digest(op_id.encode()), op_id, digest(value + tag)))


def history_probe(path, count):
    index = PrefixHistory(path)
    baseline_buckets = [0] * 256
    insert_samples = []
    updates = []
    first_past_old = None
    for i in range(count):
        name = f"synthetic-operation-{i:08d}"
        bucket = hashlib.sha256(name.encode()).digest()[0]
        baseline_buckets[bucket] += 1
        if baseline_buckets[bucket] == 257 and first_past_old is None:
            first_past_old = i + 1
        start = time.perf_counter_ns()
        before = index.written
        index.insert(name, {"digest": noise("operation", i, 32), "group": i % 16,
                            "phase": "accepted", "event": noise("event", i, 32)})
        if i % 128 == 127:
            index.db.commit()
        if i % 128 == 0:
            insert_samples.append(elapsed(start))
            updates.append(index.written - before)
    index.db.commit()
    path_samples = []
    lookup_samples = []
    for i in range(0, count, max(1, count // 250)):
        started = time.perf_counter_ns()
        assert index.lookup(f"synthetic-operation-{i:08d}") is not None
        lookup_samples.append(elapsed(started))
        path_samples.append(index.pages)
    assert index.lookup("new-after-existing-history") is None
    try:
        index.insert("synthetic-operation-00000000", {})
        raise AssertionError("duplicate identity accepted")
    except ValueError:
        pass

    # Exercise transaction faults in the scratch-only model.
    index.insert("uncommitted-after-relay", {"phase": "ambiguous"})
    index.db.rollback()
    index.db.close()
    index = PrefixHistory(path)
    assert index.lookup("uncommitted-after-relay") is None
    name = "synthetic-operation-00000000"
    for sql in ["UPDATE facts SET value=x'00' WHERE id=?",
                "DELETE FROM facts WHERE id=?",
                "DELETE FROM nodes WHERE prefix=substr(?,1,0)"]:
        index.db.execute(sql, (name,))
        try:
            index.lookup(name)
            raise AssertionError("missing or changed committed fixture state accepted")
        except IntegrityError:
            index.db.rollback()
    return {
        "rows": count, "first_legacy_bucket_overflow_at": first_past_old,
        "max_legacy_bucket": max(baseline_buckets),
        "verified_lookup": timings(lookup_samples), "max_proof_pages_sampled": max(path_samples),
        "staged_insert_only": timings(insert_samples),
        "mean_node_payload_bytes_written": round(statistics.mean(updates)),
        "sqlite": sizes(index.db),
    }


def cleanup_probe(path):
    db = open_db(path)
    db.executescript("""
        CREATE TABLE cache(id INTEGER PRIMARY KEY, expiry INTEGER, value BLOB);
        CREATE INDEX cache_expiry ON cache(expiry,id);
        CREATE TABLE progress(id INTEGER PRIMARY KEY, committed INTEGER);
        INSERT INTO progress VALUES (1, 0);
    """)
    with db:
        db.executemany("INSERT INTO cache VALUES (?, ?, ?)", [
            (i, int(i >= 4096), bytes.fromhex(noise("cache", i, 1024))) for i in range(4352)
        ])
    original_size = sizes(db)
    page_count = db.execute("PRAGMA page_count").fetchone()[0]
    db.execute(f"PRAGMA max_page_count={page_count}")
    try:
        with db:
            db.execute("UPDATE progress SET committed=1 WHERE id=1")
            db.execute("INSERT INTO cache VALUES (9000, 0, zeroblob(524288))")
        raise AssertionError("bounded native database accepted an oversized write")
    except sqlite3.OperationalError as error:
        assert "database or disk is full" in str(error), error
    db.execute("PRAGMA max_page_count=1073741823")
    eligible = db.execute("SELECT count(*) FROM cache WHERE expiry=0").fetchone()[0]
    assert eligible == 4096 and db.execute("SELECT committed FROM progress").fetchone()[0] == 0

    def batch(fail=False):
        with db:
            items = db.execute("SELECT id FROM cache WHERE expiry=0 ORDER BY expiry,id LIMIT ?",
                               (CLEANUP_ROWS,)).fetchall()
            db.executemany("DELETE FROM cache WHERE id=? AND expiry=0", items)
            if fail:
                raise RuntimeError("synthetic interrupted batch")
            db.execute("UPDATE progress SET committed=committed+? WHERE id=1", (len(items),))
        return len(items)

    try:
        batch(fail=True)
    except RuntimeError:
        pass
    db.close()
    db = open_db(path)
    assert db.execute("SELECT count(*) FROM cache WHERE expiry=0").fetchone()[0] == eligible
    assert db.execute("SELECT committed FROM progress").fetchone()[0] == 0
    samples = []
    while True:
        started = time.perf_counter_ns()
        removed = batch()
        if removed == 0:
            break
        samples.append(elapsed(started))
        assert removed <= CLEANUP_ROWS
    after = sizes(db)
    assert db.execute("SELECT committed FROM progress").fetchone()[0] == eligible
    assert db.execute("SELECT count(*) FROM cache").fetchone()[0] == 256
    with db:
        db.executemany("INSERT INTO cache VALUES (?, 1, ?)", [
            (5000 + i, bytes.fromhex(noise("fresh", i, 1024))) for i in range(2048)
        ])
    return {"initial_backlog": eligible, "remaining_backlog": 0, "rows_per_batch": CLEANUP_ROWS,
            "cycles": len(samples), "batch_ms": timings(samples), "native_sqlite_full_rolled_back": True,
            "before": original_size,
            "after": after, "after_refill": sizes(db)}


def migration_probe(path, rows):
    db = open_db(path)
    db.executescript("""
        CREATE TABLE authority(id INTEGER PRIMARY KEY, format INTEGER, revision INTEGER, progress INTEGER);
        INSERT INTO authority VALUES(1, 1, 10, 0);
        CREATE TABLE candidate(id INTEGER PRIMARY KEY, value TEXT);
    """)
    source = [(i, noise("migration", i, 32)) for i in range(rows)]

    def copy_page(expected, progress):
        batch = source[progress:progress + 128]
        with db:
            changed = db.execute("""
                UPDATE authority SET progress=?
                WHERE id=1 AND revision=? AND format=1 AND progress=?
            """, (progress + len(batch), expected, progress)).rowcount
            if changed != 1:
                return 0
            db.executemany("INSERT INTO candidate VALUES (?,?)", batch)
        return len(batch)

    for offset in range(0, 256, 128):
        assert copy_page(10, offset) == 128
    db.close()
    db = open_db(path)
    assert db.execute("SELECT format,progress FROM authority").fetchone() == (1, 256)
    assert copy_page(9, 256) == 0
    for offset in range(256, rows, 128):
        assert copy_page(10, offset) > 0
    assert db.execute("SELECT id,value FROM candidate ORDER BY id").fetchall() == source
    with db:
        changed = db.execute("""
            UPDATE authority SET format=2,revision=11
            WHERE id=1 AND format=1 AND revision=10 AND progress=?
        """, (rows,)).rowcount
        assert changed == 1
    db.close()
    db = open_db(path)
    assert db.execute("SELECT format,revision FROM authority").fetchone() == (2, 11)
    assert copy_page(10, 0) == 0
    return {"staged_rows": rows, "batch_rows": 128, "recovered_progress": 256,
            "stale_writes_rejected": True, "complete_generation_activated": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--history", type=int, default=100_000)
    parser.add_argument("--large-messages", type=int, default=8192)
    parser.add_argument("--large-groups", type=int, default=16)
    parser.add_argument("--large-identities", type=int, default=4)
    parser.add_argument("--layouts", nargs="+", choices=("snapshot", "journal", "records", "granular"),
                        default=("snapshot", "journal", "records", "granular"))
    parser.add_argument("--measure-layout", nargs=2, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.measure_layout:
        layout, path = args.measure_layout
        print(json.dumps(layout_probe(path, layout)))
        return
    if min(args.large_messages, args.large_groups, args.large_identities) <= 0:
        parser.error("layout dimensions must be positive")
    if args.history < 256:
        parser.error("--history must be at least 256")
    with tempfile.TemporaryDirectory(prefix="marmot-persistence-model-") as directory:
        root = Path(directory)
        result = {"python": sys.version.split()[0], "sqlite": sqlite3.sqlite_version, "layouts": []}
        workloads = [(512, 2, 1), (args.large_messages, args.large_groups, args.large_identities)]
        for variant, (messages, groups, identities) in enumerate(workloads):
            for layout in args.layouts:
                path = root / f"{variant}-{layout}.sqlite"
                initial = populate_layout(path, layout, messages, groups, identities)
                child = subprocess.check_output(
                    [sys.executable, __file__, "--measure-layout", layout, str(path)]
                )
                result["layouts"].append({"layout": layout, "messages": messages, "groups": groups,
                                          "identities": identities, **initial, **json.loads(child)})
        result["history"] = history_probe(root / "history.sqlite", args.history)
        result["cleanup"] = cleanup_probe(root / "cleanup.sqlite")
        result["interrupted_migration"] = migration_probe(root / "migration.sqlite", 8192)
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
