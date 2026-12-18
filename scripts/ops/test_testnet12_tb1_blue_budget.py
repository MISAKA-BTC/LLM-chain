import unittest

from testnet12_tb1_blue_budget import contribution, required_attempts


class BlueBudget(unittest.TestCase):
    def setUp(self):
        self.trace = [[str(i), 10 + 2*i, 7 + i // 2, i*1000] for i in range(13)]
        self.plan = {purpose: dict(releaseFromDaa=release, vssAndFreezeBlue=[1, 2, 3, 4, 5, end])
                     for purpose, release, end in (("EXEC", 4, 12), ("PANEL", 6, 15))}

    def test_red_is_not_an_additional_blue(self):
        proof = {"edges": 12, "blueDelta": 24, "blue.FALLBACK": 10, "blue.REAL": 1, "blue.LEGACY_HEARTBEAT": 1,
                 "red.FALLBACK": 3}
        self.assertEqual(contribution(self.trace, proof)["base"], 10)
        for change in ({"blue.FALLBACK": 13}, {"blue.unknown": 1}, {"edges": 11}, {"blue.REAL": True}):
            with self.assertRaises(ValueError):
                contribution(self.trace, proof | change)

    def test_both_origins_at_first_score_and_last_edge_before_release(self):
        budget = required_attempts(self.trace, 1, self.plan, 3)
        self.assertEqual(budget["completeOrigins"], 2)
        self.assertEqual(budget["EXEC"]["selectedEdges"], [5, 7])
        self.assertEqual(budget["PANEL"]["selectedEdges"], [7, 11])
        self.assertEqual(budget["EXEC"]["necessarySideAttempts"], [4, 7])
        self.assertEqual(budget["PANEL"]["necessarySideAttempts"], [3, 8])

    def test_unreachable_cut_differs_from_no_required_side_attempt(self):
        self.plan["PANEL"]["vssAndFreezeBlue"][-1] = 6
        self.plan["EXEC"]["vssAndFreezeBlue"][-1] = 6
        budget = required_attempts(self.trace, 1, self.plan, 3)
        self.assertIsNone(budget["PANEL"]["necessarySideAttempts"])
        self.assertEqual(budget["EXEC"]["necessarySideAttempts"], [0, 1])

    def test_partial_or_missing_scores_are_not_zero_demand(self):
        for trace in (self.trace[:-1], self.trace[:4]+self.trace[6:]):
            with self.assertRaises(ValueError):
                required_attempts(trace, 0, self.plan, 3)
