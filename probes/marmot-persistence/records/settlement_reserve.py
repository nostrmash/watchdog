#!/usr/bin/env python3
"""Synthetic SQLite reserve fault. Page quota here models native SQLite only."""

import json
from pathlib import Path
import sqlite3
import tempfile


PAGE_BYTES = 4096
MANDATORY = {
    "already_admitted_settlement": 16 * 1024,
    "exact_receipt": 8 * 1024,
    "required_inbound": 32 * 1024,
    "history_retirement": 8 * 1024,
    "recovery": 16 * 1024,
}
RESERVE_PAGES = 32


def opened(path):
    db = sqlite3.connect(path)
    db.execute(f"PRAGMA page_size={PAGE_BYTES}")
    db.executescript("""
        CREATE TABLE outbox(id INTEGER PRIMARY KEY, phase TEXT NOT NULL, bytes BLOB);
        CREATE TABLE evidence(class TEXT PRIMARY KEY, bytes BLOB);
        INSERT INTO outbox VALUES (1, 'externalized', zeroblob(64));
    """)
    return db


def limit(db, extra_pages):
    pages = db.execute("PRAGMA page_count").fetchone()[0]
    return db.execute(f"PRAGMA max_page_count={pages + extra_pages}").fetchone()[0] * PAGE_BYTES


def admission_fits(current, quota, candidate, reserve):
    return current + candidate + reserve <= quota


def capacity_error(action):
    try:
        action()
    except sqlite3.OperationalError as error:
        if "database or disk is full" not in str(error):
            raise
        return True
    return False


def settle(db):
    with db:
        for name, size in MANDATORY.items():
            db.execute("INSERT INTO evidence VALUES (?, zeroblob(?))", (name, size))
        db.execute("UPDATE outbox SET phase='settled' WHERE id=1")


def probe(directory):
    reserved = opened(directory / "reserved.sqlite")
    exhausted = opened(directory / "exhausted.sqlite")
    try:
        quota = limit(reserved, RESERVE_PAGES)
        current = quota - RESERVE_PAGES * PAGE_BYTES
        new_bytes = 8 * 1024
        required = sum(MANDATORY.values())
        assert admission_fits(current, quota, new_bytes, required)
        # Apply the reserve to a physically fitting candidate large enough to
        # displace the mandatory classes. The decision has no external effect.
        candidate_bytes = 64 * 1024
        assert admission_fits(current, quota, candidate_bytes, 0)
        assert not admission_fits(current, quota, candidate_bytes, required)

        def full_candidate():
            with reserved:
                reserved.execute("INSERT INTO outbox VALUES (2, 'prepared', zeroblob(?))", (2 * quota,))

        assert capacity_error(full_candidate)
        assert list(reserved.execute("SELECT id, phase FROM outbox")) == [(1, "externalized")]
        settle(reserved)
        assert list(reserved.execute("SELECT id, phase FROM outbox")) == [(1, "settled")]
        assert reserved.execute("SELECT SUM(length(bytes)) FROM evidence").fetchone()[0] == required
        limit(exhausted, 0)
        assert capacity_error(lambda: settle(exhausted))
        assert list(exhausted.execute("SELECT id, phase FROM outbox")) == [(1, "externalized")]
        assert exhausted.execute("SELECT COUNT(*) FROM evidence").fetchone()[0] == 0
        return {
            "sqlite": sqlite3.sqlite_version,
            "pageBytes": PAGE_BYTES,
            "reservePages": RESERVE_PAGES,
            "mandatoryPayloadBytes": MANDATORY,
            "deferredCandidatePayloadBytes": candidate_bytes,
            "oversizedCandidateRolledBack": True,
            "reservedSettlementCommitted": True,
            "settlementAtFullQuotaRolledBack": True,
        }
    finally:
        reserved.close()
        exhausted.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="marmot-reserve-") as temporary:
        print(json.dumps(probe(Path(temporary)), indent=2))
