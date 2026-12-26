"""Offline checks for the unadopted timing reader."""
import unittest

from testnet12_tb1_selected_replay import check_results, queries


class ReaderTests(unittest.TestCase):
    def test_occupied_cut_and_uninterrupted_role_share_one_origin(self):
        rows = [(f"{i+2:0128x}", i*3, i//2, 0, f"{i+1:0128x}") for i in range(4000)]
        rates = {name:[1]*4 for name in ("EXEC","PANEL","ROLE")}
        payload, expected, summary = queries(rows, [0], rates, {900})
        self.assertEqual(len(expected), 18)
        self.assertEqual(expected[4], ("occupiedFreeze", 267))
        self.assertEqual(summary["roleTiming"], 1)
        self.assertEqual(summary["combinedTiming"], 0)
        self.assertEqual(payload.splitlines()[900].split()[-1], b"1")

    def test_mismatch_or_truncation_is_never_a_match(self):
        expected = [("timingOnly", 268), ("occupiedFreeze", 284)]
        raw = "0 TimingOnly 268\n1 OccupiedFreeze 284\n"
        self.assertEqual(sum(check_results(expected, raw).values()), 2)
        for wrong in ("", raw+raw, raw.replace("284", "283"), raw.replace("268", "269"),
                      raw.replace("OccupiedFreeze", "TimingOnly"), raw.replace("1 ", "2 ")):
            with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                check_results(expected, wrong)
