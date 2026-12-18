from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import test_testnet12_mad2_stopped as fixture
import testnet12_mad2_cold_fleet as fleet


class Fleet(TestCase):
    def setUp(self):
        f = fixture.Stopped()
        self.addCleanup(f.doCleanups)
        f.setUp()
        self.fixture = f
        self.sessions = {u: ["ssh", u] for u in f.pairs}
        self.rows = {u: dict(db="stopped-database.12345678", seat="stopped-seat.87654321",
                             pin=f.pins[u], pair=p) for u, p in f.pairs.items()}
        self.unit = next(iter(self.sessions))
        self.enterContext(patch.object(fleet, "archives", return_value={u: u.encode() for u in f.pairs}))
        self.remote = self.enterContext(patch.object(fleet.subprocess, "run", side_effect=self.send))

    def folder(self):
        return Path(self.enterContext(TemporaryDirectory())).resolve()

    def send(self, argv, **kwargs):
        return SimpleNamespace(returncode=0, stdout=fleet.canonical(self.rows[argv[1]]))

    def test_capture_recheck_and_changed_location(self):
        dest = self.folder()
        rows = fleet.run(self.sessions, "a"*40, dest, action="capture")
        pins = fleet.document((dest / "complete.json").read_bytes())
        opts = dict(action="recheck", previous=rows, expected=pins)
        self.assertEqual(rows, fleet.run(self.sessions, "a"*40, self.folder(), **opts))
        rows[self.unit]["seat"] = "stopped-seat.abcdefgh"
        self.assertRaisesRegex(ValueError, "changed capture", fleet.run, self.sessions, "a"*40,
                               self.folder(), **opts)
        self.assertEqual(self.remote.call_count, 8)

    def test_partial_failure_preserves_other_results_without_retry(self):
        self.rows[self.unit]["pair"]["stoppedSince"] = "bad"
        dest = self.folder()
        with self.assertRaisesRegex(ValueError, self.unit):
            fleet.run(self.sessions, "b"*40, dest, action="capture")
        self.assertEqual(self.remote.call_count, 4)
        self.assertEqual(fleet.document((dest / "incomplete.json").read_bytes()),
                         dict(unconfirmed=[self.unit], retryAllowed=False))
        self.assertEqual(len(list(dest.glob("*.service.json"))), 3)
        self.assertFalse((dest / "complete.json").exists())

    def test_open_before_recheck_and_detect_changed_state(self):
        import testnet12_mad2_balances as balances
        import testnet12_mad2_isolation as isolation
        f = self.fixture
        def read(session, operations, unit, **kwargs):
            self.assertEqual(kwargs["pin"], f.pins[unit])
            return f.openings[unit]
        opts = dict(root=f.root, receipt=f.expected, release=f.opts["release"], tracked={},
                    stops={u: dict(unit=u, receipt=f.expected, bootSha256=p["bootSha256"], stoppedSince="123")
                           for u, p in f.pairs.items()})
        with patch.object(balances, "QUERY", balances.digest({})), patch.object(isolation, "inspect", read):
            result = fleet.prepare(self.sessions, f.opts["operations"], self.folder(), **opts)
            self.assertEqual(set(result["plans"]), set(self.sessions))
            self.assertEqual(self.remote.call_count, 8)
            with patch.dict(opts["stops"][self.unit], stoppedSince="124"):
                with self.assertRaisesRegex(ValueError, "different stopped"):
                    fleet.prepare(self.sessions, f.opts["operations"], self.folder(), **opts)
            f.openings[self.unit]["state"]["virtual"] += 1
            dest = self.folder()
            with self.assertRaisesRegex(ValueError, "frozen state differs"):
                fleet.prepare(self.sessions, f.opts["operations"], dest, **opts)
            self.assertFalse((dest / "complete.json").exists())
