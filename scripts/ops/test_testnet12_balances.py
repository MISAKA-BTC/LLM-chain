"""Set T12_BALANCES33 to balances33 for the external snapshot regressions."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_audit_fixtures import read_pinned
from testnet12_balances import INPUTS, reconcile


@unittest.skipUnless(os.getenv("T12_BALANCES33"), "requires the public balances33 observations")
class Balances33Tests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(os.environ["T12_BALANCES33"])
        cls.files = {key: read_pinned(root / key, pin) for key, pin in INPUTS.items()}

    def test_pair_and_large_snapshots(self):
        result = reconcile(self.files)
        self.assertEqual((result["reportedOutputs"], result["normalOutputsChecked"]), (61887, 68))
        self.assertEqual(result["distinctBonds"], 1)
        self.assertEqual(result["afterSingleBondSompi"], 233_193_271_732_808)
        self.assertIsNone(result["spendableSompi"])

    def test_reject_mixed_points_missing_locks_and_bad_totals(self):
        for mutation in [
            lambda f: f["d/pair.json"]["last"]["accepted"].update(virtualDaa=30627),
            lambda f: f["d/pair.json"]["last"]["bond"].update(nowDaa=30626),
            lambda f: f["locks.json"]["b"]["items"].remove(f["d/pair.json"]["first"]["lock"]),
            lambda f: f["checked.json"]["rows"][0].update(unlisted=0),
            lambda f: f["checked.json"]["rows"][1].update(other=0),
            lambda f: f["d/sdk.json"]["rows"][0]["mature"]["normal"].pop(),
            lambda f: f["d/sdk.json"]["rows"][1]["pending"]["normal"].clear(),
            lambda f: f["d/sdk.json"]["rows"].pop(),
        ]:
            with self.subTest(line=mutation.__code__.co_firstlineno):
                files = deepcopy(self.files)
                mutation(files)
                with self.assertRaises(ValueError):
                    reconcile(files)
