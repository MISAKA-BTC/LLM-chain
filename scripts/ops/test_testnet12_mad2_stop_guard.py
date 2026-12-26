from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_mad2_stop_guard as guard


class StopGuard(TestCase):
    def setUp(self):
        self.unit = next(iter(guard.PORTS))
        self.state = dict(pid=12, generation="a")
        self.before = dict(service=dict(importEpoch=7))
        self.point = dict(daa=77, virtual=78, block="p", parents=["p"])
        self.request = dict(binding=guard.sha256(guard.canonical(self.before)).hexdigest(), point=self.point)
        self.reader = Mock()
        self.reader.read.return_value = self.point
        self.emit = self.enterContext(patch.object(guard, "emit"))
        self.enterContext(patch.object(guard, "receive", side_effect=self.receive))
        self.enterContext(patch.object(guard, "live_arguments", return_value=(12, [])))
        self.enterContext(patch.object(guard, "observation", return_value=self.before["service"]))
        self.observe = self.enterContext(patch.object(guard.service, "observe", return_value=self.state))
        self.enterContext(patch.object(guard, "generation", return_value=dict(bootSha256="a"*64, activeSince=1, execSince=1)))
        self.stop = self.enterContext(patch.object(guard.subprocess, "run"))
        self.enterContext(patch.object(guard.subprocess, "check_output", return_value=
            "ActiveState=inactive\nMainPID=0\nExecMainStatus=0\nResult=success\nInactiveEnterTimestampMonotonic=123\n"))

    def receive(self):
        return dict(stop=self.emit.call_args.args[0]["token"]) if self.emit.called else self.request

    def execute(self, mode="stop"):
        guard.guard(self.unit, self.state, self.before, self.reader, mode)

    def test_inspect(self):
        self.execute("inspect")
        self.stop.assert_not_called()

    def test_changed_after_acknowledgement(self):
        self.observe.side_effect = [self.state, self.state, dict(self.state, generation="b")]
        self.assertRaisesRegex(ValueError, "service changed", self.execute)
        self.stop.assert_not_called()

    def test_tip_moved_same_daa(self):
        self.reader.read.side_effect = [self.point, dict(self.point, block="q")]
        self.assertRaisesRegex(ValueError, "expired stop point", self.execute)
        self.stop.assert_not_called()

    def test_late(self):
        with patch.object(guard.time, "monotonic", side_effect=[0, 5]):
            self.assertRaisesRegex(ValueError, "expired stop acknowledgement", self.execute)
        self.stop.assert_not_called()

    def test_normal(self):
        self.execute()
        self.stop.assert_called_once()
        self.assertEqual(self.emit.call_args.args[0]["stoppedSince"], "123")
