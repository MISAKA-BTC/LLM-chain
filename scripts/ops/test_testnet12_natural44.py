"""Set T12_EPOCH_ROOT to the parent of natural44 and window40."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_natural44 import CAP, deficits, inspect, load


class FixedComparison(unittest.TestCase):
    def test_exact_cap_and_one_byte_over(self):
        rows = [[1, CAP + 5, 6], [2, CAP + 5, 5], [3, CAP + 5, 4]]
        self.assertEqual(deficits(rows[:2])["over"], 0)
        self.assertEqual(deficits(rows)["extra"], [1, 1, 1])
        self.assertEqual(deficits(rows)["worst"], rows[2])


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires natural44 and window40")
class Natural44(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_prior_is_included_and_success_is_unknown(self):
        out = inspect(self.data)
        self.assertEqual((out["overlappingNative"], out["recentNative"], out["nativeRefusals"]), (1951, 54, 2005))
        self.assertEqual((out["transportRefusals"], out["recentTransport"], out["otherDeferrals"]), (1085, 77, 3))
        self.assertEqual(out["pruningStartsInExtract"], 0)
        self.assertEqual((out["stillShortAtFixedHeadroom"], out["recentStillShort"]), (421, 0))
        self.assertEqual(out["positiveResidualBytesMinMedianMax"], [32150457, 1702083092, 3072136525])
        self.assertEqual(out["peakUtc"], "2026-12-15T17:01:14.389000+00:00")
        self.assertEqual(out["peakDaa"], 6612)
        self.assertEqual(out["requestedBytes"] - out["peakAvailableBytes"] - (3 << 30), 3072136525)
        for key in ("bindingLimit", "measuredReleaseBytes", "reservationSuccessAfterRelease"):
            self.assertIsNone(out[key])
        for key in ("causalLinkVerified", "pruningAdvanceVerified", "ibdRecoveryVerified"):
            self.assertFalse(out[key])

    def test_same_count_different_interval(self):
        data = deepcopy(self.data)
        report = data["result.json"]
        report["recent"] = report["low"]["deficits"]
        with self.assertRaisesRegex(ValueError, "fixed-headroom"):
            inspect(data)

    def test_cannot_add_overlapping_records_or_mix_processes(self):
        for case in ("repeat", "pid", "start"):
            data = deepcopy(self.data)
            if case == "repeat":
                samples = data["input.gz"]["delay"]
                samples.insert(0, samples[0])
            elif case == "pid":
                data["prior"]["pid"] += 1
            else:
                data["input.gz"]["other"][0][1] = "start"
            with self.subTest(case=case), self.assertRaises(ValueError):
                inspect(data)

    def test_peak_must_match_original_log_and_observed_point(self):
        data = deepcopy(self.data)
        data["detail.txt"] = data["detail.txt"].replace("1197762909", "1197762910")
        with self.assertRaisesRegex(ValueError, "peak refusal"):
            inspect(data)
        data = deepcopy(self.data)
        data["point"]["daaScore"] += 1
        with self.assertRaisesRegex(ValueError, "pruning point"):
            inspect(data)

    def test_changed_native_availability_or_transport_limit(self):
        data = deepcopy(self.data)
        data["input.gz"]["delay"][-1][2] = 1
        with self.assertRaisesRegex(ValueError, "fixed-headroom"):
            inspect(data)
        data = deepcopy(self.data)
        data["result.json"]["cap"] = 3_000_000_000
        with self.assertRaisesRegex(ValueError, "budget"):
            inspect(data)
