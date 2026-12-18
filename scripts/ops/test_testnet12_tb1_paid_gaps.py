from collections import Counter
from unittest import TestCase
from unittest.mock import Mock

from testnet12_tb1_paid_gaps import first_gap


class FirstGap(TestCase):
    def setUp(self):
        self.rows = [(str(i), score, i, i*1000) for i, score in enumerate((10, 13, 14, 18, 20))]
        self.edges = [(2, True, False), (0, False, True), (3, False, False)]
        self.clock, self.count = Mock(), Counter()

    def run_cuts(self, *cuts):
        return first_gap(self.rows, self.edges, self.clock, 10, cuts, self.count)

    def test_first_missing_not_last_requested_point_decides_body_coverage(self):
        self.assertEqual(self.run_cuts(9, 1), 1)
        self.clock.check.assert_called_once_with(self.count, 0, {0: 2}, None)

    def test_only_single_step_with_observed_rejoin_is_replayed(self):
        for cut, reason in [(2, "needsMultipleSteps"), (5, "ineligible"), (9, "outsideBodyCoverage"),
                            (3, "alreadyExact")]:
            self.run_cuts(cut)
            self.assertEqual(self.count[reason], 1)
        self.edges[-1] = (3, True, False)
        self.run_cuts(5)
        self.assertEqual(self.count["missingRejoinEdge"], 1)
        self.clock.check.assert_not_called()

    def test_missing_suffix_and_wrong_merge_size_fail_closed(self):
        with self.assertRaises(ValueError):
            self.run_cuts(11)
        self.edges[0] = (1, True, False)
        with self.assertRaises(ValueError):
            self.run_cuts(1)
