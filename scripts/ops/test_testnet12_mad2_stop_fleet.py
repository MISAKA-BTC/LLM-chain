from unittest import TestCase
from unittest.mock import Mock

import test_testnet12_mad2_cutover as fixture
import testnet12_mad2_stop_fleet as fleet


class Fleet(TestCase):
    def setUp(self):
        f = fixture.Cutover()
        self.addCleanup(f.doCleanups)
        f.setUp()
        inputs = f.run_capture()
        self.records = f.root / "stop"
        self.records.mkdir(mode=0o700)
        self.opts = dict(**f.options, root=f.archive.path, receipt=f.archive.receipt, stop=True)
        self.guards = {}
        for unit in fleet.PORTS:
            guard = Mock(unit=unit, operations=f.operations, mode="stop",
                         binding=fleet.archive.digest(inputs["ordinary_after"][unit]))
            token = fleet.archive.digest(unit)
            guard.check.return_value = dict(unit=unit, token=token, point=dict(f.final),
                                                  generation=dict(bootSha256="a"*64, activeSince=10))
            guard.stop.return_value = dict(unit=unit, token=token, bootSha256="a"*64, stoppedSince="123")
            self.guards[unit] = guard
        self.first = next(iter(self.guards.values()))

    def execute(self):
        return fleet.run(self.guards, self.records, **self.opts)

    def test_missing_acknowledgement(self):
        self.first.check.side_effect = TimeoutError()
        self.assertRaises(TimeoutError, self.execute)
        for guard in self.guards.values():
            guard.stop.assert_not_called()

    def test_changed_parent(self):
        self.first.check.return_value["point"]["parents"] = ["b"*128]
        self.assertRaisesRegex(ValueError, "expired", self.execute)
        for guard in self.guards.values():
            guard.stop.assert_not_called()

    def test_different_service(self):
        self.first.binding = "f"*64
        self.assertRaisesRegex(ValueError, "wrong ordinary", self.execute)
        for guard in self.guards.values():
            guard.check.assert_not_called()

    def test_inspection_only(self):
        for guard in self.guards.values():
            guard.mode = "inspect"
        self.opts.pop("stop")
        self.assertEqual(len(self.execute()), 4)
        for guard in self.guards.values():
            guard.stop.assert_not_called()

    def test_partial_stop_no_retry(self):
        self.first.stop.side_effect = TimeoutError()
        self.assertRaisesRegex(ValueError, "inspect stop", self.execute)
        self.assertTrue((self.records / "incomplete.json").exists())
        self.assertFalse((self.records / "complete.json").exists())
        for guard in self.guards.values():
            guard.stop.assert_called_once()

    def test_all_confirmed(self):
        self.assertEqual(len(self.execute()), 4)
        self.assertTrue((self.records / "complete.json").exists())

    def test_mismatched_stop_boot_is_unconfirmed(self):
        self.first.stop.return_value["bootSha256"] = "b"*64
        self.assertRaisesRegex(ValueError, "inspect stop", self.execute)
        self.assertFalse((self.records / "complete.json").exists())
        self.assertTrue((self.records / "incomplete.json").exists())
