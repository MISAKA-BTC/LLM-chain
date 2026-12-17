import os
from pathlib import Path
import unittest

from testnet12_fork41_ledger import inspect, Ledger, REFERENCE, legacy_element


class LedgerTests(unittest.TestCase):
    def test_matches_reference_with_subtraction_and_wrapping(self):
        a, b = (b"a", b"one"), (b"b", b"two")
        self.assertEqual(legacy_element(b"aone"), REFERENCE["element"](b"aone", 1))
        ledger = Ledger([a, b])
        ops = [(1, b"aone"), (1, b"btwo")]
        self.assertEqual(ledger.commitment(), REFERENCE["commitment"](ops, 1)["commitment"])
        ledger.apply(a, False)
        self.assertEqual(ledger.commitment(), REFERENCE["commitment"](ops + [(-1, b"aone")], 1)["commitment"])

    def test_duplicate_or_wrong_value_fails_before_mutation(self):
        pair = (b"key", b"original")
        ledger = Ledger([pair])
        initial = ledger.commitment()
        for args in [(pair, True), ((pair[0], b"different"), False)]:
            with self.assertRaises(ValueError):
                ledger.apply(*args)
            self.assertEqual(ledger.commitment(), initial)
        ledger.apply(pair, False)
        with self.assertRaises(ValueError):
            ledger.apply(pair, False)
        self.assertEqual(ledger.db, {})

    @unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires the public fork41 ledger")
    def test_replay_entire_ledger_by_accepting_hash(self):
        result = inspect(Path(os.environ["T12_EPOCH_ROOT"]))
        self.assertEqual([s["utxos"] for s in result["applied"]], [154900, 154900, 154901])
        self.assertEqual([s["daa"] for s in result["applied"]], [30658, 30658, 30659])
        self.assertTrue(result["undoExact"] and result["redoExact"])
        self.assertFalse(result["nodeRestartVerified"])
