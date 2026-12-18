import unittest

from testnet12_tb1_cut_bodies import check_overlap
from testnet12_tb1_cut_envelope import close_ranges, pending_bound


class Bounds(unittest.TestCase):
    def setUp(self):
        self.plan = {purpose: dict(vssAndFreezeBlue=[2, 4, 6, 8, 10, end], releaseFromDaa=release)
                     for purpose, end, release in (("EXEC", 12, 13), ("PANEL", 14, 15))}
        self.trace = [(str(i), i+100, i+7, i*10) for i in range(16)]

    def test_release_exclusive_final_inclusive(self):
        proof = close_ranges(self.trace, self.plan, 4)
        self.assertEqual(proof["observedRanges"], {"EXEC": [11, 12], "PANEL": [13, 14]})
        self.assertEqual((proof["complete"], proof["insideBoth"]), (1, 1))
        self.plan["PANEL"]["vssAndFreezeBlue"][-1] = 16
        self.assertEqual(close_ranges(self.trace, self.plan, 4)["insideBoth"], 0)

    def test_second_child_at_same_score_is_also_in_range(self):
        self.trace.insert(12, ("other", 112, 18, 115))
        for i in range(13, len(self.trace)):
            name, blue, daa, stamp = self.trace[i]
            self.trace[i] = (name, blue+1, daa, stamp)
        self.assertEqual(close_ranges(self.trace, self.plan, 4)["observedRanges"]["EXEC"], [11, 13])

    def test_no_bound_if_cut_could_be_skipped_before_rejoin(self):
        self.assertEqual(pending_bound(4, [3, 17]), 9)
        for cuts in ([3, 16], [3, 3], [3, 2], [False, 90]):
            with self.subTest(cuts=cuts), self.assertRaises(ValueError):
                pending_bound(4, cuts)

    def test_missing_score_incomplete_tail_and_reordered_plan(self):
        for trace in (self.trace[:-1], self.trace[:3]+self.trace[4:]):
            with self.assertRaises(ValueError):
                close_ranges(trace, self.plan, 4)
        self.plan["EXEC"]["vssAndFreezeBlue"][2] = 8
        with self.assertRaises(ValueError):
            close_ranges(self.trace, self.plan, 4)

    def test_historical_branch_must_join_reference_and_end_before_fit(self):
        history = self.trace[-3:][::-1]
        check_overlap(self.trace, history, 23)
        with self.assertRaises(ValueError):
            check_overlap(self.trace, history, 22)
        with self.assertRaises(ValueError):
            check_overlap(self.trace, history[:1]+history[2:], 23)
