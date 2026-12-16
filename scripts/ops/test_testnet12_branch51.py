"""Offline branch observations. Set T12_EPOCH_ROOT to the evidence parent."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

import testnet12_branch51 as branch


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "external branch51 observations required")
class Branch51(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = branch.load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, name):
        return {**self.data, name: deepcopy(self.data[name])}

    def test_local_times_and_later_merge(self):
        result = branch.inspect(self.data)
        self.assertEqual((result["qwenTipChanges"], result["qwenAdvancesWithoutRemoval"]), (5, 4))
        self.assertEqual((result["oldParent"], result["genuineRed"], result["claimsFoundAtObservation"]), (2, 2, 0))
        self.assertLess(result["seat5DoneFromSwitchSeconds"], 0)
        self.assertEqual(result["node0SendFromSwitchSeconds"], 349.650122309)
        self.assertIsNone(result["refusalCause"])
        self.assertIsNone(result["authorizationExpiry"])

    def test_tip_change_alone_is_not_removal(self):
        for index, count in ((17, 1), (18, 0)):
            data = self.changed("events.json")
            data["events.json"][index]["removes"] = count
            with self.assertRaisesRegex(ValueError, "tip change"):
                branch.inspect(data)

    def test_cross_host_clock_and_parent_replacement(self):
        data = self.changed("events.json")
        data["events.json"][18]["switch"] = data["events.json"][5]["switch"]
        with self.assertRaisesRegex(ValueError, "local switch"):
            branch.inspect(data)
        data = self.changed("events.json")
        data["events.json"][18]["parent"] = data["events.json"][18]["atSend"]
        with self.assertRaisesRegex(ValueError, "submission"):
            branch.inspect(data)

    def test_merge_requires_claim_lookup_and_genuine_red(self):
        data = self.changed("merge.json")
        row = data["summary.json"]["rows"][1]
        for peer in data["merge.json"].values():
            peer["out"][row["block"]]["available"] = False
        with self.assertRaisesRegex(ValueError, "Claim"):
            branch.inspect(data)
        for peer in data["merge.json"].values():
            entry = peer["out"][row["block"]]
            entry["available"] = True
            entry["children"][row["chosen"]]["palwMergeView"]["genuineRedBlocks"] = []
        with self.assertRaisesRegex(ValueError, "Red"):
            branch.inspect(data)


if __name__ == "__main__":
    unittest.main()
