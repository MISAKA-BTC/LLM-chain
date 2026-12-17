"""Set T12_EPOCH_ROOT to the parent of window50."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_window50 import adjacent, cross_check, inspect, load, peer_window


class Brackets(unittest.TestCase):
    def test_no_extrapolation_or_interpolation(self):
        samples = [[0]*6, [0]*6, [1]*6]
        self.assertEqual([adjacent([10, 20, 30], samples, t) for t in (9, 15, 25, 31)], [None, 0, None, None])


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires window50")
class Window50(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_pairs_and_samples_are_not_lease_ownership(self):
        out = inspect(self.data)
        self.assertEqual([out["peers"][h]["transportRefusals"] for h in "abcd"], [181, 0, 160, 182])
        self.assertEqual((out["modalRecords"], out["doubleRecords"], out["distinctSourcePairs"]), (141, 8, 4))
        self.assertEqual(out["journalGapUS"], [2492, 805, 40622, 7627])
        relay = out["peers"]["a"]
        self.assertEqual((relay["periodicTransportBytes"]["2343480007"], relay["nativeDeferrals"]), (61, 126))
        for field in ("reservationOwners", "overlapDuration", "requestedBlocks", "uniqueSyncCount"):
            self.assertIsNone(out[field])
        self.assertTrue(out["overlapsEarlierWindow"])
        self.assertFalse(out["causalLinkVerified"])

    def test_monotonic_time_and_source_identity(self):
        for field in (2, 3, 4, 5):
            peers = deepcopy(self.data["peers.json"])
            peers["rows"][32][field] += 1
            with self.subTest(field=field), self.assertRaises(ValueError):
                cross_check(self.data["journal.json"]["c"], peers, self.data["cross.json"])

    def test_order_matters_even_if_the_histogram_matches(self):
        data = dict(self.data)
        data["memory.json"] = deepcopy(data["memory.json"])
        first, second = data["memory.json"]["a"]["memory"][:2]
        first[1:], second[1:] = second[1:], first[1:]
        with self.assertRaisesRegex(ValueError, "adjacent reservation"):
            peer_window(data, "a")

    def test_different_process_or_pruning_point(self):
        for field in ("pid", "points"):
            data = dict(self.data)
            data["memory.json"] = deepcopy(data["memory.json"])
            data["memory.json"]["a"][field] = 0 if field == "pid" else ["00"*64]
            with self.subTest(field=field), self.assertRaises(ValueError):
                peer_window(data, "a")
