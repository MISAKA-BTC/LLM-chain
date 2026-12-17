from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_epoch38_totals import inspect, load, totals


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public address totals")
class TotalsTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.inputs, cls.accounts, cls.views = load(Path(os.environ["T12_EPOCH_ROOT"]))

    def test_debit_and_credit_are_one_checkpoint_apart(self):
        result = inspect(self.inputs, self.accounts, self.views)
        self.assertEqual(result["netSompi"], -75885)
        self.assertFalse(result["individualRpcResponsesRetained"])

    def test_unchanged_daa_and_matching_balances_do_not_excuse_mixed_sink(self):
        with self.assertRaisesRegex(ValueError, "unstable checkpoint"):
            totals(self.views["totals50.json"], self.accounts, self.inputs[1], 30650, self.inputs[2]["selected"])

    def test_same_totals_require_same_outputs_and_registration(self):
        for field in ("amount", "blockDaaScore"):
            views = deepcopy(self.views)
            for peer in views["repeat50.json"].values():
                peer["u"]["outpoints"][0][field] += 1
            with self.assertRaisesRegex(ValueError, "different address or registration"):
                inspect(self.inputs, self.accounts, views)

    def test_duplicate_credit_on_all_peers_fails(self):
        views = deepcopy(self.views)
        for peer in views["repeat50.json"].values():
            peer["totals"][self.accounts[0]["addr"]] += 682965
        with self.assertRaisesRegex(ValueError, "credit mismatch"):
            inspect(self.inputs, self.accounts, views)

    def test_matching_net_does_not_allow_swapping_value_between_addresses(self):
        views = deepcopy(self.views)
        for peer in views["repeat50.json"].values():
            peer["totals"][self.accounts[0]["addr"]] += 1
            peer["totals"][self.accounts[1]["addr"]] -= 1
        with self.assertRaisesRegex(ValueError, "credit mismatch"):
            inspect(self.inputs, self.accounts, views)
