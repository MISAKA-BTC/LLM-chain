"""Set T12_EPOCH_ROOT to E for the fixed public deferred39 observations."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_deferred39 import crosses, decision, load, reconcile


class Schedule(unittest.TestCase):
    def test_first_crossing_only_even_with_equal_scores_or_jump(self):
        self.assertEqual([decision(d) for d in (30646, 30647, 30649, 30650)], [31251, 31251, 31253, 31255])
        self.assertTrue(crosses(31252, 31253, 31253))
        self.assertTrue(crosses(31252, 31254, 31253))
        self.assertFalse(crosses(31253, 31253, 31253))
        self.assertFalse(crosses(31253, 31254, 31253))


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires deferred39, epoch35, epoch36 and epoch38")
class Deferred39(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, name):
        return {**self.data, name: deepcopy(self.data[name])}

    def test_known_zero_does_not_establish_payment_or_burn(self):
        result = reconcile(self.data)
        self.assertEqual(result["knownZeroReserves"], 6)
        self.assertEqual(result["emptyCoinbaseCrossings"], [30643, 30651, 30653])
        self.assertEqual([row["thresholdReachedAtBatch"] for row in result["fees"]], [True] + [False] * 5)
        self.assertEqual(result["fees"][4], dict(selectedDaa=30649, feeSompi=758850, workerSompi=682965,
                         remainderSompi=75885, registrationDaa=30650, decisionDaa=31253, thresholdReachedAtBatch=False))
        self.assertFalse(result["internalFirstDecisionVerified"] or result["duplicateProcessingExcludedInternally"])
        for key in ("internalParticipationSompi", "qualityDeferredSompi", "internalBeneficiaries",
                    "unissuedSompi", "paidSompi", "burnedSompi"):
            self.assertIsNone(result[key])

    def test_unknown_zero_or_shifted_registration_fails_even_on_all_peers(self):
        for case in ("known", "born", "point"):
            with self.subTest(case=case):
                data = self.changed("batch39.json")
                for peer in data["batch39.json"].values():
                    u = peer["u"]
                    if case == "known":
                        u["reserveBalances"][4]["known"] = False
                    elif case == "born":
                        u["outpoints"][4]["blockDaaScore"] = 30649
                    else:
                        u["outpoints"][-1]["outpoint"] = u["outpoints"][4]["outpoint"]
                with self.assertRaises(ValueError):
                    reconcile(data)

    def test_transactions_must_come_from_a_parent_of_the_recorded_block(self):
        data = self.changed("at-30651.gz")
        data["at-30651.gz"]["before"]["parentsByLevel"][0] = []
        with self.assertRaisesRegex(ValueError, "not a parent"):
            reconcile(data)

    def test_two_ordinary_transactions_share_one_rounding_source(self):
        row = reconcile(self.data)["fees"][-1]
        self.assertEqual(row["feeSompi"], 785137 + 763825)
        self.assertEqual(row["remainderSompi"], 154896)
        self.assertEqual(row["workerSompi"], 1394066)
        data = self.changed("plan.json")
        task, = data["plan.json"]["tasks"]["31255"]
        task.update(feePortion=785137 // 10 + 763825 // 10, outputs=[1394067])
        with self.assertRaisesRegex(ValueError, "per-source split"):
            reconcile(data)

    def test_changed_receipt_or_page_boundary_fails(self):
        data = self.changed("pages.json")
        data["pages.json"]["b"]["pages"][1][0] = data["plan.json"]["start"]
        with self.assertRaisesRegex(ValueError, "history page"):
            reconcile(data)
        data = self.changed("late")
        data["late"]["chainBlockAcceptedTransactions"][-1]["acceptedTransactions"][0]["verboseData"]["transactionId"] = "0" * 128
        with self.assertRaisesRegex(ValueError, "V2 receipt"):
            reconcile(data)

    def test_cannot_relabel_second_block_as_first_decision(self):
        data = self.changed("at-30651.gz")
        data["at-30651.gz"]["before"]["daaScore"] = 30651
        with self.assertRaisesRegex(ValueError, "first crossing"):
            reconcile(data)
