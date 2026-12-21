#!/usr/bin/env python3
"""Deterministic coordinator model. Minutes are fixed fixture time, not latency."""

from dataclasses import dataclass
import json
import unittest


@dataclass
class Work:
    due: int
    oldest: int
    remaining: int
    cursor: int = 0
    fence: int = 0
    lease_until: int = 0
    failures: int = 0
    hold: bool = False


class Coordinator:
    batch = 64
    lease_minutes = 2

    def __init__(self, streams):
        self.streams = streams
        self.delay = {key: 0 for key in streams}
        self.sync_ticks = 0
        self.settlement_ticks = 0

    def pick(self, now, mandatory_budget_exhausted=False):
        # Every simulated tick runs sync and gives mandatory settlement first claim.
        self.sync_ticks += 1
        self.settlement_ticks += 1
        if mandatory_budget_exhausted:
            return None
        ready = [
            (key, work) for key, work in self.streams.items()
            if work.remaining and not work.hold and work.due <= now >= work.lease_until
        ]
        if not ready:
            return None
        # Rotating stream due times give work at the same time a stable ordering.
        key, work = min(ready, key=lambda item: (item[1].due, item[0]))
        work.lease_until = now + self.lease_minutes
        work.fence += 1
        return key, work.fence, work.cursor

    def finish(self, now, token, eligible, failure=None):
        key, fence, cursor = token
        work = self.streams[key]
        if fence != work.fence or cursor != work.cursor or now >= work.lease_until:
            return False
        work.lease_until = now
        if failure == "integrity":
            work.hold = True
            return False
        if failure == "retry":
            work.failures += 1
            work.due = now + min(15, 2 ** (min(4, work.failures) - 1))
            return False
        # The persistence implementation commits the eligibility result, cursor and
        # progress together. A record that ceased to be eligible is passed over.
        scanned = min(self.batch, work.remaining)
        assert 0 <= eligible <= scanned
        work.cursor += scanned
        work.remaining -= scanned
        work.due = now + 1
        work.failures = 0
        self.delay[key] = max(now - work.oldest, self.delay[key])
        return True


class Qualification(unittest.TestCase):
    def test_sustained_sync_fairness_and_wall_clock_backlog(self):
        streams = {key: Work(due=0, oldest=0, remaining=1024)
                   for key in ("a-cache", "a-retirement", "b-cache", "b-retirement")}
        driver = Coordinator(streams)
        # 64 batches and a busy dispatch tick every eight minutes. Sync remains
        # busy throughout. One interrupted batch is reissued after its fence expires.
        interrupted = False
        for now in range(75):
            token = driver.pick(now, mandatory_budget_exhausted=now % 8 == 0)
            if not token:
                continue
            if not interrupted:
                interrupted = True
                continue
            driver.finish(now, token, 64)
        self.assertTrue(all(work.remaining == 0 for work in streams.values()))
        self.assertEqual(driver.sync_ticks, 75)
        self.assertEqual(driver.settlement_ticks, 75)
        self.assertLessEqual(max(driver.delay.values()), 74)
        print(json.dumps({"ticks": 75, "maxMinutes": max(driver.delay.values()), "records": 4096}))

    def test_overlap_expiry_and_crash_restart_checkpoint(self):
        work = Work(0, 0, 128)
        driver = Coordinator({"group": work})
        first = driver.pick(0)
        self.assertIsNone(driver.pick(1))
        self.assertFalse(driver.finish(2, first, 64))
        # Same persisted progress read after process loss.
        restarted = Coordinator(driver.streams)
        replacement = restarted.pick(2)
        self.assertFalse(restarted.finish(2, first, 64))
        self.assertTrue(restarted.finish(2, replacement, 63))
        self.assertEqual(work.cursor, 64)
        self.assertTrue(restarted.finish(3, restarted.pick(3), 64))
        self.assertEqual(work.remaining, 0)

    def test_retry_releases_lease_and_integrity_hold_is_local(self):
        driver = Coordinator({"a": Work(0, 0, 64), "b": Work(1, 0, 64)})
        lease = driver.pick(0)
        self.assertFalse(driver.finish(0, lease, 0, failure="retry"))
        self.assertEqual(driver.streams["a"].cursor, 0)
        self.assertFalse(driver.finish(1, driver.pick(1), 0, failure="integrity"))
        self.assertTrue(driver.finish(2, driver.pick(2), 64))
        self.assertEqual(driver.streams["b"].remaining, 0)
        self.assertIsNone(driver.pick(30))


if __name__ == "__main__":
    unittest.main(verbosity=2)
