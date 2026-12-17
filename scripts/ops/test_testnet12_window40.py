"""Set T12_EPOCH_ROOT to the parent of window40 for the pinned journal regression."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_window40 import inspect, load, refusal, summary


class RefusalTests(unittest.TestCase):
    def test_exact_fit_is_not_a_refusal(self):
        self.assertEqual(refusal(0, 8, 7)["missingBytes"], 1)
        for value in (8, 9, -1, False):
            with self.assertRaises(ValueError):
                refusal(0, 8, value)

    def test_even_median_and_no_observations(self):
        self.assertEqual(summary([]), {})
        self.assertEqual(summary([5, 1, 9, 2]), dict(min=1, median=3.5, p95=9, max=9))


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires the pinned window40 journal")
class PublicWindow(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.prune, cls.pressure = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_two_request_sizes_three_senders_and_separate_pruning_limits(self):
        result = inspect(self.prune, self.pressure)
        peers = result["peers"]
        self.assertEqual(result["transportRefusalRecords"], 837)
        self.assertEqual(result["reportedCumulativeIncrease"], 663)
        self.assertEqual(peers["b"]["transport"], {})
        for label, counts, peak in [("a", [53, 212], 344_740_059), ("c", [57, 225], 2_160_518_420),
                                    ("d", [77, 213], 1_058_659_285)]:
            series = peers[label]["series"]
            self.assertEqual([r["records"] for r in series], counts)
            self.assertEqual(series[1]["largest"]["requestedBytes"] - series[0]["largest"]["requestedBytes"], 15)
            self.assertEqual(peers[label]["transport"]["largest"]["missingBytes"], peak)
        self.assertEqual(peers["a"]["processBudget"]["records"], 283)
        self.assertEqual(peers["a"]["logicalRam"][0]["missingBytes"], 26_261_658)
        self.assertIsNone(result["independentIbdFailures"])
        self.assertFalse(result["emptyDbRecoveryVerified"])
        self.assertFalse(result["reservationReleaseVerified"])
        self.assertFalse(result["pruningAdvanceVerified"])

    def test_same_total_cannot_move_new_records_to_another_sender(self):
        swapped = deepcopy(self.pressure)
        swapped["c"]["overall"] -= 1
        swapped["d"]["overall"] += 1
        with self.assertRaisesRegex(ValueError, "overlapping counters"):
            inspect(self.prune, swapped)

    def test_reject_duplicate_record_changed_time_or_wrong_point(self):
        for change in ("duplicate", "shift", "point", "limit", "misclassified", "available"):
            with self.subTest(change=change):
                data = deepcopy(self.prune)
                ram = next(row for row in data["a"]["entries"] if row[1] == "ram")
                sender = data["c"]["entries"]
                if change == "duplicate":
                    sender[0][4] = data["d"]["entries"][0][4]
                elif change == "shift":
                    sender[0][0] = sender[1][0]
                elif change == "point":
                    ram[2] = [data["b"]["point"]["hash"]]
                elif change == "limit":
                    ram[3][2] += 1
                elif change == "misclassified":
                    ram[1] = "native"
                else:
                    largest = max(sender, key=lambda row: row[3][0] - row[3][1])
                    largest[3][1] += 1
                with self.assertRaises(ValueError):
                    inspect(data, self.pressure)

    def test_reject_folding_the_detail_into_cumulative(self):
        pressure = deepcopy(self.pressure)
        pressure["a"]["overall"] += pressure["a"]["transport"]
        with self.assertRaisesRegex(ValueError, "overlapping"):
            inspect(self.prune, pressure)
