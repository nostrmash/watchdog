#!/usr/bin/env python3
"""Exceptional authenticated-history cases against the development model."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import model


class HistoryExceptions(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.path = Path(scratch.name) / "history.sqlite"
        self.index = model.PrefixHistory(self.path)
        self.addCleanup(self.index.db.close)

    def insert(self, identity):
        with self.index.db:
            self.index.insert(identity, {"phase": "accepted"})

    def test_exact_identity_and_orphan_deny_absence(self):
        self.insert("Incident_A")
        self.assertIsNone(self.index.lookup("incident_a"))
        self.assertIsNotNone(self.index.lookup("Incident_A"))
        self.index.db.execute("INSERT INTO facts VALUES (?, ?, ?)", ("orphan", b"{}", b""))
        with self.assertRaises(model.IntegrityError):
            self.index.lookup("orphan")
        with self.assertRaises(model.IntegrityError):
            self.index.insert("orphan", {})
        self.index.db.rollback()
        self.assertIsNone(self.index.lookup("orphan"))

    def test_missing_head_holds_instead_of_initializing(self):
        self.insert("durable-identity")
        with self.index.db:
            self.index.db.execute("DELETE FROM head")
        with self.assertRaises(model.IntegrityError):
            model.PrefixHistory(self.path)

    def test_injected_route_collision_rolls_back_whole_admission(self):
        # Stub routing only. Page/fact authentication still uses the real digest.
        original = model.digest

        def colliding_route(data):
            return "0" * 64 if data.startswith(b"fixture-collision-") else original(data)

        with patch.object(model, "digest", colliding_route):
            names = [f"fixture-collision-{i}" for i in range(model.LEAF_RECORDS + 1)]
            for name in names[:-1]:
                self.insert(name)
            head = self.index.root()
            with self.assertRaises(model.IntegrityError):
                self.insert(names[-1])
            self.assertEqual(self.index.root(), head)
            self.assertIsNone(self.index.lookup(names[-1]))
            self.assertIsNotNone(self.index.lookup(names[0]))


if __name__ == "__main__":
    unittest.main(verbosity=2)
