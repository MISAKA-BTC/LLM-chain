"""T12_EPOCH_ROOT points to the parent of the external epoch38 reports."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_epoch38 import load, reconcile


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public epoch38 reports")
class Epoch38(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.inputs = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_maturity_and_distinct_credit(self):
        report, origins, fee = deepcopy(self.inputs)
        for row in report["rows"]:
            for key in ("mature", "pending", "boundary"):
                row[key].reverse()
        fee["ids"] = dict(reversed(list(fee["ids"].items())))
        result = reconcile(report, origins, fee)
        self.assertEqual([(r["threshold"], r["sompi"]) for r in result["matureTransitions"]],
                         [(30649, 663_334), (30650, 1_467_979)])
        self.assertEqual(result["selectedTransactionId"], fee["ids"][fee["selected"]])
        self.assertEqual((result["selectedStasisCredits"], result["selectedStasisSompi"]), (1, 682_965))
        self.assertEqual(result["separatePendingAt500Sompi"], 639_214)
        self.assertFalse(result["ledgerRestoreVerified"])
        self.assertFalse(result["sdkExecuted"])

    def test_wrong_age_outpoint_or_bucket(self):
        for mutate in [
            lambda rows, origins: origins[0].update(registered=origins[0]["originDaa"]),
            lambda rows, origins: rows[2]["mature"].append(rows[2]["pending"].pop()),
            lambda rows, origins: rows[3]["mature"].clear(),
            lambda rows, origins: rows[4]["mature"].append(rows[4]["mature"][0]),
            lambda rows, origins: rows[3]["boundary"].pop(),
            lambda rows, origins: rows[5]["boundary"].pop(2),
            lambda rows, origins: rows[3].update(exact=False),
        ]:
            with self.subTest(line=mutate.__code__.co_firstlineno):
                report, origins, fee = deepcopy(self.inputs)
                mutate(report["rows"], origins)
                with self.assertRaises(ValueError):
                    reconcile(report, origins, fee)

    def test_fee_and_stasis_not_maturity(self):
        for i, bucket, correction in [(4, 1, 758_850), (4, 2, 682_965), (5, 1, -639_214), (3, 0, -663_334)]:
            with self.subTest(i=i, bucket=bucket):
                report, origins, fee = deepcopy(self.inputs)
                row = report["rows"][i]
                row["amounts"][bucket] += correction
                row["sdk"] = row["amounts"][:2] + [0]
                with self.assertRaises(ValueError):
                    reconcile(report, origins, fee)

    def test_wrong_fork_or_duplicate_id(self):
        for mutate in [
            lambda f, other: f.update(selected=other),
            lambda f, other: f.update(parent=other),
            lambda f, other: f.update(registered=f["selected"]),
            lambda f, other: f["ids"].update({other: f["ids"][f["selected"]]}),
            lambda f, other: f.update(remainder=0),
        ]:
            with self.subTest(line=mutate.__code__.co_firstlineno):
                report, origins, fee = deepcopy(self.inputs)
                mutate(fee, next(k for k in fee["ids"] if k != fee["selected"]))
                with self.assertRaises(ValueError):
                    reconcile(report, origins, fee)
