import json
import unittest

from testnet12_ibd_leases import inspect, inspect_log, inspect_loopback_leases


class IbdLeases(unittest.TestCase):
    def test_loopback_is_not_a_node_shutdown_or_native_budget_test(self):
        rows = [
            b"transport mono_us=1 event=reserve bank=1 lease=3 class=Transport bytes=24 pending=true seq=1\n",
            b"transport mono_us=2 event=release bank=1 lease=3 class=Transport bytes=24 seq=2 pending_released=24 "
            b"reserved_after=0 pending_after=0 external_failed=false\n",
            b"test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.0s\n",
        ]
        receipt = inspect_loopback_leases(rows)
        self.assertEqual(receipt["lastReleaseSeqReservedPending"], {"1": [2, 0, 0]})
        self.assertNotIn("shutdownOffset", receipt)
        with self.assertRaises(ValueError):
            inspect(rows)
        for bad in (self.lines, rows[:2], rows[::2], rows + rows[:1],
                    [rows[0], rows[1].replace(b"pending_after=0", b"pending_after=1"), rows[2]]):
            with self.assertRaises(ValueError):
                inspect_loopback_leases(bad)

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

    def refused(self, *changes):
        # seq=4 is logged after seq=5 and 6. The latter changes pending from 32 to 24.
        refusal = (
            b"[DEBUG] transport mono_us=7 event=native_refused bank=1 kind=local bytes=977 request_pending=true "
            b"total_left=976 native_left=1000 probe_measured=true probe_bytes=1008 pending_bytes=32 live_left=976 "
            b"local_available=976 min_total=true min_native=false min_live=true "
            b"transport_bytes=24 snapshot_bytes=0 native_bytes=24 cache_bytes=0 "
            b"host_bytes=NA cgroup_bytes=NA lazyfree_status=unknown lazyfree_age_ms=NA lazyfree_eligible_bytes=0 "
            b"class=Native seq=4\n"
        )
        for old, new in changes:
            self.assertIn(old, refusal)
            refusal = refusal.replace(old, new)
        lines = self.lines.copy()
        for i, seq in enumerate(range(4, 8), 5):
            lines[i] = lines[i].replace(f"seq={seq}".encode(), f"seq={seq + 1}".encode())
        lines.insert(7, refusal)
        return lines

    def test_refusal_observes_bank_sequence_and_does_not_charge(self):
        for changes in (
            (),
            ((b"probe_bytes=1008", b"probe_bytes=8"), (b"live_left=976", b"live_left=0"),
             (b"local_available=976 min_total=true", b"local_available=0 min_total=false")),
            ((b"native_refused", b"budget_refused"), (b"class=Native", b"class=Transport"),
             (b"native_left", b"class_left"), (b"min_native", b"min_class"),
             (b"kind=local bytes=977", b"kind=external bytes=976"),
             (b"probe_measured=true probe_bytes=1008", b"probe_measured=false probe_bytes=NA"),
             (b"live_left=976", b"live_left=NA"), (b"min_live=true", b"min_live=false")),
        ):
            result = inspect(self.refused(*changes))
            self.assertEqual(result["lastReleaseSeqReservedPending"], {"1": [8, 0, 0]})
            self.assertEqual(result["chargedBytes"], {"Native": 24, "Transport": 24})
            self.assertEqual(result["events"], inspect(self.lines)["events"])

    def test_refusal_report_preserves_receipt_and_counts_ties_once(self):
        cases = [
            (self.refused(), "Native:total+live"),
            (self.refused((b"native_refused", b"budget_refused"), (b"class=Native", b"class=Transport"),
                          (b"native_left", b"class_left"), (b"min_native", b"min_class"),
                          (b"probe_bytes=1008", b"probe_bytes=8"), (b"live_left=976", b"live_left=0"),
                          (b"local_available=976 min_total=true", b"local_available=0 min_total=false")), "Transport:live"),
            (self.refused((b"kind=local bytes=977", b"kind=external bytes=976")), "Native:external"),
        ]
        for rows, cause in cases:
            with self.subTest(cause=cause):
                report = inspect(rows, refusals=True)
                self.assertEqual(report.pop("refusalsByBank"), {"1": {cause: 1}})
                sample = report.pop("firstRefusalByBank")["1"][cause]
                self.assertEqual(sample, dict(seq=4, requestedBytes=976 if cause.endswith("external") else 977,
                                              localAvailableBytes=0 if cause == "Transport:live" else 976,
                                              pendingBytes=32, hostBytes=None, cgroupBytes=None))
                self.assertEqual(report, inspect(rows))

    def test_refusal_requires_exact_snapshot_and_reason(self):
        for old, new in (
            (b"transport_bytes=24 snapshot_bytes=0", b"transport_bytes=23 snapshot_bytes=1"),
            (b"native_bytes=24 cache_bytes=0", b"native_bytes=23 cache_bytes=1"),
            (b"pending_bytes=32", b"pending_bytes=24"), (b"pending_bytes=32", b""),
            (b"probe_measured=true", b"probe_measured=false"), (b"probe_bytes=1008", b"probe_bytes=NA"),
            (b"live_left=976", b"live_left=1008"), (b"local_available=976", b"local_available=975"),
            (b"min_total=true", b"min_total=false"), (b"min_native=false", b"min_native=true"),
            (b"min_live=true", b"min_live=false"), (b"native_left=1000", b"native_left=976"),
            (b"kind=local", b"kind=external"), (b"bytes=977", b"bytes=976"),
            (b"request_pending=true", b"request_pending=1"), (b"native_refused", b"budget_refused"),
            (b"kind=local", b"kind=local kind=local"), (b"bank=1", b"bank=1 bank=1"),
            (b"mono_us=7", b"mono_us=7 mono_us=7"),
        ):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                inspect(self.refused((old, new)))

    def test_refusal_limits_persist_only_within_a_nonzero_bank(self):
        lines = self.refused()
        empty = self.refused(
            (b"seq=4", b"seq=9"), (b"transport_bytes=24", b"transport_bytes=0"),
            (b"native_bytes=24", b"native_bytes=0"), (b"pending_bytes=32", b"pending_bytes=0"),
            (b"total_left=976 native_left=1000", b"total_left=1024 native_left=1024"),
            (b"probe_bytes=1008", b"probe_bytes=976"), (b"min_total=true", b"min_total=false"),
        )[7]
        lines.insert(-1, empty)
        self.assertEqual(inspect(lines)["lastReleaseSeqReservedPending"], {"1": [8, 0, 0]})
        for key in (b"total_left", b"native_left"):
            changed = empty.replace(key + b"=1024", key + b"=1025")
            with self.assertRaises(ValueError):
                inspect(lines[:-2] + [changed, lines[-1]])
        separate = empty.replace(b"seq=9", b"seq=1").replace(b"bank=1", b"bank=2").replace(b"1024", b"1025")
        self.assertEqual(inspect(lines[:-2] + [separate, lines[-1]])["leases"], 3)
        with self.assertRaises(ValueError):
            inspect(lines[:-2] + [separate.replace(b"bank=2", b"bank=0"), lines[-1]])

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
