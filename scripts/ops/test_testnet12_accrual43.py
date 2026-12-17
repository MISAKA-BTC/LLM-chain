"""Set T12_EPOCH_ROOT to the parent of the pinned accrual43 directory."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_accrual43 import load, reconcile


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires accrual43 observations")
class Accrual43(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, name):
        return {**self.data, name: deepcopy(self.data[name])}

    def test_only_one_rounding_for_the_two_transactions_in_the_same_source(self):
        result = reconcile(self.data)
        self.assertEqual((result["ordinaryTransactions"], result["lineages"], result["sourceBlocks"]), (6, 3, 5))
        self.assertTrue(result["combinedSource"].startswith("b41f7fe3"))
        self.assertTrue(result["acceptedBlock"].startswith("8357a0ec"))
        self.assertEqual([result[k] for k in ("acceptedDaa", "registeredDaa", "decisionDaa")], [30663, 30664, 31267])
        self.assertEqual(result["fees"], [832125, 729237])
        self.assertEqual(result["grossSompi"], 1561362)
        self.assertEqual(result["workerSompi"], 1405226)
        self.assertEqual(result["perTransactionFloorSompi"], 156135)
        self.assertEqual(result["sourceFloorSompi"], 156136)
        self.assertEqual(result["replacementPortions"], [84297, 156136])
        self.assertEqual(result["scheduledSompi"], 240433)
        self.assertEqual(result["initialLineageReadsWithChangedSink"], 3)
        for k in ("decisionObserved", "settlementVerified", "reorgUndoRedoVerified", "ibdVerified", "restartVerified"):
            self.assertFalse(result[k])

    def test_no_double_counting_or_omission_during_replacement(self):
        for case in ("append", "omit", "floor", "prior"):
            data = self.changed("supplement.json")
            extra = data["supplement.json"]
            rows = extra["tasks"]["31267"]
            if case == "append":
                rows.insert(0, rows[0])
                extra["portion"] += 84297
            elif case == "omit":
                rows.pop(0)
                extra["portion"] -= 84297
            elif case == "floor":
                rows[1].update(feePortion=156135, outputs=[1405227])
                extra["portion"] -= 1
            else:
                extra["past"]["h"] = rows[1]["h"]
            with self.subTest(case=case), self.assertRaises(ValueError):
                reconcile(data)

    def test_same_fee_cannot_change_source_or_previous_output(self):
        for case in ("source", "prev", "double"):
            data = self.changed("extended.gz")
            txs = data["extended.gz"]["chainBlockAcceptedTransactions"][-2]["acceptedTransactions"]
            if case == "source":
                txs[-1]["verboseData"]["blockHash"] = txs[0]["verboseData"]["blockHash"]
            elif case == "prev":
                txs[-1]["inputs"][0]["previousOutpoint"]["index"] = 1
            else:
                txs[-1]["inputs"][0]["previousOutpoint"] = txs[1]["inputs"][0]["previousOutpoint"]
            with self.subTest(case=case), self.assertRaises(ValueError):
                reconcile(data)

    def test_registration_cannot_be_moved_or_repriced(self):
        for name, value in (("blockDaaScore", 30663), ("amount", 1405227), ("present", False)):
            data = self.changed("combined.json")
            for row in data["combined.json"].values():
                row["u"]["outpoints"][0][name] = value
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "observed output"):
                reconcile(data)

    def test_mixed_or_reordered_observations_do_not_validate(self):
        data = self.changed("extended.json")
        data["extended.json"]["a"]["last"] = data["fleet.json"]["a"]["first"][0]
        with self.assertRaisesRegex(ValueError, "mixed read point"):
            reconcile(data)
        data = self.changed("lineage.json")
        data["lineage.json"]["b"]["hashes"].reverse()
        with self.assertRaisesRegex(ValueError, "original source"):
            reconcile(data)
