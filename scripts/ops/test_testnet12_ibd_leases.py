import json
import unittest

from testnet12_ibd_leases import inspect, inspect_log


class IbdLeases(unittest.TestCase):
    def setUp(self):
        events = (
            "reserve bank=1 lease=2 class=Native bytes=16 pending=false owner=native.rs:12 available_before=1024 seq=1",
            "reserve bank=1 lease=3 class=Transport bytes=24 pending=true owner=transport.rs:24 available_before=1008 seq=2",
            "grow lease=2 additional=8 bytes=24 bank=1 seq=3",
            "split bank=1 source=2 lease=4 class=Native bytes=12 pending_bytes=8",
            "merge source=4 lease=2 bytes=12 bank=1 pending_bytes=8",
            "release bank=1 lease=4 class=Native bytes=0 seq=4 pending_released=0 "
            "reserved_after=48 pending_after=32 external_failed=false",
            "materialized bank=1 lease=2 class=Native pending_released=8 pending_after=24 seq=5 external_failed=false",
            "release bank=1 lease=3 class=Transport bytes=24 seq=6 pending_released=24 "
            "reserved_after=24 pending_after=0 external_failed=false",
            "release bank=1 lease=2 class=Native bytes=24 seq=7 pending_released=0 "
            "reserved_after=0 pending_after=0 external_failed=false",
        )
        self.lines = [f"[DEBUG] transport mono_us={i} event={event}\n".encode() for i, event in enumerate(events, 1)]
        self.lines.append(b"[INFO ] Kaspad main is returning; process exit pending\n")

    def test_partial_pending_transfer_and_independent_release_order(self):
        for lines in (self.lines, self.lines[:7] + self.lines[7:9][::-1] + self.lines[9:]):
            result = inspect(iter(lines))
            self.assertIs(result["observedLeasesReleased"], True)
            self.assertEqual(result["leases"], 3)
            self.assertEqual(result["chargedBytes"], {"Native": 24, "Transport": 24})
            self.assertEqual(result["lastReleaseSeqReservedPending"], {"1": [7, 0, 0]})

    def test_recomputed_receipt_matches_json_and_detects_a_changed_release(self):
        stored = json.loads(json.dumps(inspect(iter(self.lines))))
        self.assertEqual(inspect(iter(self.lines)), stored)
        stored["lastReleaseSeqReservedPending"]["1"][1] = 1
        self.assertNotEqual(inspect(iter(self.lines)), stored)

    def test_missing_event_including_zero_byte_drop_or_shutdown(self):
        for i in range(len(self.lines)):
            with self.subTest(missing=i), self.assertRaises(ValueError):
                inspect(self.lines[:i] + self.lines[i + 1:])

    def test_shutdown_boundary_and_exact_exit_status(self):
        import json
        from pathlib import Path
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "receiver.log"
            record = Path(directory) / "receiver-exit.json"
            log.write_bytes(b"".join(self.lines))
            normal = dict(pid=42, returncode=0, requested=True, exitSignal=None, forced=False, timedOut=False,
                          groupRemaining=False, killWaitTimedOut=False, preStopLogBytes=len(self.lines[0]))
            record.write_text(json.dumps(normal))
            self.assertEqual(inspect_log(log)["pid"], 42)
            for change in (dict(returncode=False), dict(preStopLogBytes=log.stat().st_size), dict(forced=True)):
                record.write_text(json.dumps(dict(normal, **change)))
                with self.assertRaises(ValueError):
                    inspect_log(log)

    def test_inconsistent_ownership_or_phase(self):
        for i, old, new in (
            (1, b"lease=3", b"lease=2"), (3, b"lease=4", b"lease=3"),
            (2, b"bytes=24", b"bytes=25"), (3, b"pending_bytes=8", b"pending_bytes=12"),
            (4, b"source=4", b"source=2"), (4, b"pending_bytes=8", b"pending_bytes=0"),
            (5, b"bytes=0", b"bytes=12"), (6, b"pending_released=8", b"pending_released=0"),
            (6, b"external_failed=false", b"external_failed=true"), (7, b"bank=1", b"bank=2"),
            (7, b"pending_released=24", b"pending_released=0"), (8, b"Native", b"Transport"),
            (8, b"external_failed=false", b"external_failed=true"), (8, b"bytes=24", b"bytes=24 bytes=24"),
            (8, b"seq=7", b"seq=8"), (8, b"seq=7", b"seq=6"),
            (7, b"reserved_after=24", b"reserved_after=0"), (5, b"pending_after=32", b"pending_after=0"),
            (8, b"external_failed=false", b""), (9, b"\n", b""),
        ):
            lines = self.lines.copy()
            self.assertIn(old, lines[i])
            lines[i] = lines[i].replace(old, new)
            with self.subTest(index=i, change=new), self.assertRaises(ValueError):
                inspect(lines)

    def test_double_release_premature_exit_and_missing_classes(self):
        lines = self.lines
        for case in (
            lines[:9] + lines[8:],
            lines[:8] + lines[9:] + lines[8:9],
            [line.replace(b"Native", b"Transport") for line in lines],
            [line.replace(b"Transport", b"Native") for line in lines],
        ):
            with self.assertRaises(ValueError):
                inspect(case)


if __name__ == "__main__":
    unittest.main()
