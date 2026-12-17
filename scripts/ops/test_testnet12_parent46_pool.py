"""Set T12_EPOCH_ROOT to the parent of parent46."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_parent46_pool import inspect, load


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires parent46")
class Parent46Pool(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_candidates_are_not_an_independence_or_selection_measure(self):
        out = inspect(self.data)
        self.assertEqual((out["peers"], out["candidateSeats"], out["operatorIds"]), (4, 24, 24))
        self.assertEqual((out["publicKeyFingerprints"], out["rawKeysMatched"]), (24, 2))
        self.assertEqual((out["bondScripts"], out["sameTransactionSameScriptOutputs"], out["mergedOrExcluded"]), (17, 8, 0))
        for field in ("operatingEntities", "selectionHistory", "independentOperators", "honestFraction"):
            self.assertIsNone(out[field])

    def test_even_unanimous_duplicates_or_substitutions_fail(self):
        for case in ("operator", "key", "index", "script", "raw"):
            data = deepcopy(self.data)
            for peer, row in data["pool.json"].items():
                seats, keys = row["pool"]["seats"], row["keys"]
                a, b = data["pool-check.json"]["sameScript"][:2]
                if case == "operator":
                    seats[0]["operator"] = seats[1]["operator"]
                elif case == "key":
                    keys[a] = keys[b]
                elif case == "index":
                    seats[0]["index"] = seats[1]["index"]
                elif case == "script":
                    row["reads"]["outpoints"][0]["scriptHex"] = "00" * 69
                else:
                    data["bond.json"][peer]["bond"][b] = "00" * 2592
            with self.subTest(case=case), self.assertRaises(ValueError):
                inspect(data)

    def test_wrong_point_or_same_size_wrong_shared_group(self):
        data = deepcopy(self.data)
        data["pool.json"]["d"]["last"] = "00" * 64
        with self.assertRaisesRegex(ValueError, "observation point"):
            inspect(data)
        data = deepcopy(self.data)
        shared = data["pool-check.json"]["sameScript"]
        shared[0] = shared[1]
        with self.assertRaisesRegex(ValueError, "shared transaction"):
            inspect(data)
