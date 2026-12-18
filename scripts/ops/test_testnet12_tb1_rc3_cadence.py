from unittest import TestCase

import testnet12_tb1_rc3_cadence as cadence
from testnet12_tb1_native_preview import compact_rounds, E, read


class Cadence(TestCase):
    def test_exact_pair_and_same_stride(self):
        rows = [(None, i, i//2, i) for i in range(5)]
        hits, both = cadence.paired_closes(rows, compact_rounds(), 16, 368)
        self.assertEqual(hits[392, 410], 4)
        self.assertEqual(both[392, 410, 736], 4)
        self.assertEqual(both[392, 410, 745], 0)
        self.assertEqual(hits[396, 410], 0)  # EXEC at release
        self.assertEqual(hits[392, 414], 0)  # PANEL at release
        self.assertEqual(hits[394, 402], 0)  # too few children
        self.assertEqual(hits[387, 410], 2)  # Only the rotations with EXEC at 194 reach Final at 210.
        self.assertEqual(hits[386, 410], 0)
        self.assertEqual(hits[385, 410], 0)

    def test_skip_cannot_be_an_exact_close(self):
        rows = [(None, 2*i, i//2, i) for i in range(5)]
        hits, both = cadence.paired_closes(rows, compact_rounds(), 16, 368)
        self.assertEqual(both[784, 820, 1472], 4)
        self.assertFalse(any(a % 2 or p % 2 for a, p in hits))
        self.assertFalse(any(k % 2 for _, _, k in both))

    def test_invalid_history_or_deadline(self):
        rows = [(None, i, i//2, i) for i in range(5)]
        for bad in (rows[::-1], rows[:2], [(None, True, 0, 0), *rows[2:]]):
            with self.assertRaisesRegex(ValueError, "score cycle"):
                cadence.paired_closes(bad, compact_rounds(), 16, 368)
        with self.assertRaisesRegex(ValueError, "paid windows"):
            cadence.paired_closes(rows, compact_rounds(), 16, 367)

    def test_public_snapshot(self):
        history = read(E/"tb1-rc3-history-478.json")
        result = cadence.review(history)
        self.assertEqual(result, read(E/"tb1-worker-clock-509.json")["cadence"])
        self.assertEqual(result["commonPairAndStrideCounts"]["following"]["recent"], 0)
        self.assertEqual(result["commonPairAndStrideCounts"]["earlier"]["following"], 0)
        history["selectedScores"][7][1] += 1
        with self.assertRaisesRegex(ValueError, "wrong RC3 history"):
            cadence.review(history)
