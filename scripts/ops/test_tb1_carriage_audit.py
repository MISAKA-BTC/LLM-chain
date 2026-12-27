from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"drills"))
from testnet12_tb1_carriage_audit import accepted, summarize, unique, wire_details


class Selected(unittest.TestCase):
    def setUp(self):
        self.rows = [dict(sink=i, parent=i-1, parents=[i-1], blue=i, daa=i//2, algo=8,
                          transactions=1 if i == 2 else 2) for i in range(5)]

    @staticmethod
    def batch(parent, child):
        return [("ROLE", dict(txid=parent["sink"]))]

    def test_distinguishes_first_pending_empty_and_confirmed(self):
        report = summarize(self.rows, self.batch)
        self.assertEqual(report["acceptedTxBlue"], {1: 1, 3: 3})
        self.assertEqual(report["pendingAtTip"], 1)
        self.assertEqual(report["daaSteps"], {0: 2, 1: 2})
        self.assertEqual(report["tags"], {"ROLE": 2})

    def test_duplicate_in_separate_blocks(self):
        with self.assertRaisesRegex(ValueError, "repeated"):
            summarize(self.rows, lambda *_: [("JOB", dict(txid=3))])

    def test_child_must_be_direct_and_single(self):
        for key, value in [("parents", [1, 2]), ("parent", 4), ("blue", 1), ("daa", 0)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                summarize([*self.rows[:3], dict(self.rows[3], **{key: value})], self.batch)

    def test_no_partial_receipt(self):
        with self.assertRaisesRegex(ValueError, "missing receipt"):
            summarize(self.rows, lambda *_: [])

    def test_unrelated_inclusion(self):
        with self.assertRaisesRegex(ValueError, "different inclusion"):
            accepted(dict(selected=self.rows[1], inclusion={"included": []}),
                     dict(included=["other"]), *self.rows[1:3])

    def test_worker_accounting_is_separate_from_wire(self):
        core = dict(tag="TB1RDY03", transactionId="tx", signedHash="hash", inputs=["v"])
        self.assertEqual(wire_details(dict(core, action="post", fee=1, bond=2, width=1)), core)
        self.assertNotEqual(wire_details(dict(core, unexpected=0)), core)

    def test_duplicate_input_field(self):
        with self.assertRaises(ValueError):
            unique([("rows", []), ("rows", [])])
