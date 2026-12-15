import os
from pathlib import Path
import unittest

from testnet12_epoch35_fees import inspect, source_fees, split, wallet_age


def transaction(txid, source, fee):
    inp = dict(previousOutpoint=dict(transactionId=txid + "-input", index=0),
               verboseData=dict(utxoEntry=dict(amount=fee + 100)))
    return dict(subnetworkId="00" * 20, payload="010032", inputs=[inp], outputs=[dict(value=100)],
                verboseData=dict(transactionId=txid, blockHash=source))


class Epoch35Fees(unittest.TestCase):
    @unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires the pinned fee history")
    def test_public_selected_path_and_worker_outputs(self):
        result = inspect(Path(os.environ["T12_EPOCH_ROOT"]) / "epoch35")
        self.assertEqual((result["blocks"], result["transactions"], result["sourceGroups"]), (1425, 328, 289))
        self.assertEqual((result["diffPerBlock"], result["changedDaa"]), (5, 135))
        self.assertFalse(result["validatorSettlementVerified"])

    def test_five_public_rounding_differences(self):
        for daa, left, right, reserve, outputs in [
            (30143, 723237, 704837, 142806, [634354, 650914]),
            (30182, 777325, 856137, 163345, [699593, 770524]),
            (30403, 798475, 754987, 155345, [679489, 718628]),
            (30559, 762825, 696275, 145909, [626648, 686543]),
            (30611, 776137, 1127187, 190331, [698524, 1014469]),
        ]:
            with self.subTest(daa=daa):
                actual, shares = split({"left": left, "right": right})
                self.assertEqual(actual, reserve)
                self.assertEqual(sorted(shares.values()), outputs)
                self.assertEqual((left + right) // 10, actual + 1)
                self.assertEqual(left + right, actual + sum(outputs))

    def test_combine_transactions_of_one_source_before_rounding(self):
        rows = [transaction("x", "a", 19), transaction("y", "a", 19), transaction("z", "b", 19)]
        groups, members = source_fees(rows, set())
        self.assertEqual(members, {"a": ["x", "y"], "b": ["z"]})
        self.assertEqual(split(groups), (4, {"a": 35, "b": 18}))
        self.assertEqual(split({}), (0, {}))

    def test_input_identity_is_global_and_includes_output_index(self):
        spent = set()
        a = transaction("a", "first", 100)
        b = transaction("b", "next", 101)
        b["inputs"][0]["previousOutpoint"] = dict(transactionId="a-input", index=1)
        source_fees([a], spent)
        source_fees([b], spent)
        with self.assertRaisesRegex(ValueError, "repeated fee input"):
            source_fees([a], spent)
        with self.assertRaisesRegex(ValueError, "invalid fee"):
            source_fees([transaction("c", "first", -1)], set())

    def test_age_uses_the_registering_child_even_at_boundary(self):
        output = dict(value=731419, scriptPublicKey="000176ab")
        row = dict(present=True, isCoinbase=True, amount=731419, scriptVersion=1, scriptHex="76ab", blockDaaScore=29921)
        for age, expected in [(499, "stasis"), (500, "pending"), (999, "pending"), (1000, "mature")]:
            for original in (29920, 29921):
                self.assertEqual(wallet_age(row, original, 29921, 29921 + age, output), expected)
        for key, value in [("present", False), ("isCoinbase", False), ("amount", 731420),
                           ("scriptVersion", 0), ("scriptHex", "76ac"), ("blockDaaScore", 29920)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                wallet_age(dict(row, **{key: value}), 29920, 29921, 30634, output)
        with self.assertRaisesRegex(ValueError, "registration"):
            wallet_age(row, 29919, 29921, 30634, output)
