from unittest import TestCase
from unittest.mock import patch

import testnet12_mad2_cold_pair as c


class Cold(TestCase):
    unit = "misaka-t12-seat5.service"
    db = "stopped-database.abcdefgh"
    seat = "stopped-seat.1234ABCD"
    script = (c.Path(__file__).resolve().parents[1] / "drills/testnet12_stopped_seat_backup.sh").read_bytes()

    def mock(self, obj, key, **kwargs):
        return self.enterContext(patch.object(obj, key, **kwargs))

    def setUp(self):
        self.state = self.mock(c, "inspect", return_value=dict(pid=0, effectiveSha256="a"*64))
        self.stop = self.mock(c.cold, "stopped", return_value={"epoch": 9})
        self.shell = self.mock(c.subprocess, "check_output", return_value=str(c.BASE / self.seat).encode())
        self.mock(c, "private_directory")
        self.mock(c, "check_pair")
        self.pair = dict(pairSha256="a"*64, manifestSha256="b"*64)
        self.copy = self.mock(c.cold, "capture", return_value=(c.BASE / self.db, self.pair))
        self.verify = self.mock(c.recovery, "verify", return_value=self.pair)

    def test_ledger_output_is_bound_to_copy(self):
        path = self.shell.return_value
        digest = self.mock(c.recovery, "sha", return_value="a"*64)
        self.shell.return_value = path + b"\nledger SHA256: " + b"a"*64 + b"\n"
        self.assertEqual(c.run(self.unit, "capture", self.script)["seat"], self.seat)
        digest.assert_called_once_with(c.BASE / self.seat / "host-ledger/host-ledger-v1")
        for extra in (b"other", b"ledger SHA256: " + b"b"*64, b"other\npath"):
            self.shell.return_value = path + b"\n" + extra + b"\n"
            self.assertRaises(ValueError, c.run, self.unit, "capture", self.script)
        self.copy.assert_called_once()

    def test_capture_then_fresh_verification(self):
        result = c.run(self.unit, "capture", self.script)
        self.assertEqual(result, c.run(self.unit, "recheck", b"", result))
        self.copy.assert_called_once_with(self.unit, c.cold.DB, c.BASE, 64 << 30)
        self.assertEqual(self.verify.call_count, 2)
        self.assertIsNone(self.verify.call_args.kwargs["expected"])
        self.shell.assert_called_once()

    def test_no_writes_on_inspection_running_or_modified_script(self):
        self.state.return_value["pid"] = 12
        self.assertEqual(c.run(self.unit, "inspect", b"")["pid"], 12)
        self.assertRaisesRegex(ValueError, "running", c.run, self.unit, "capture", self.script)
        self.state.return_value["pid"] = 0
        self.assertRaisesRegex(ValueError, "script", c.run, self.unit, "capture", b"changed")
        self.shell.assert_not_called()

    def test_restart_before_db(self):
        self.stop.side_effect = [1, 2]
        self.assertRaisesRegex(ValueError, "changed during", c.run, self.unit, "capture", self.script)
        self.copy.assert_not_called()

    def test_other_location(self):
        old = dict(db="../"+self.db, seat=self.seat, pair=self.pair, pin=self.pair["pairSha256"])
        self.assertRaisesRegex(ValueError, "basenames", c.run, self.unit, "recheck", b"", old)
        self.verify.assert_not_called()
