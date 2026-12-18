from collections import Counter
from unittest import TestCase
from unittest.mock import Mock, patch
from pathlib import Path

from testnet12_tb1_paid_gaps import extend, first_gap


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


class SuffixTests(TestCase):
    def test_require_peer_and_boundary_agreement(self):
        shared = ({"a": 1, "b": 2}, {"a": 3, "b": 4})
        for kind in ("match", "peer", "boundary", "trace"):
            with self.subTest(kind=kind):
                last = (shared[0], {"a": 3, "b": 0}) if kind == "peer" else shared
                trace = ["a", "b"]
                with patch("testnet12_tb1_paid_gaps.read", return_value=trace if kind != "trace" else []), \
                     patch("testnet12_tb1_paid_gaps.load_section", side_effect=[shared, shared, last]):
                    args = Path("base"), Path("extension"), trace, {"a": 1}, {"a": 5 if kind == "boundary" else 3}
                    if kind == "match":
                        self.assertEqual(extend(*args), shared)
                    else:
                        with self.assertRaises(ValueError):
                            extend(*args)


class PaidStageBounds(TestCase):
    def test_total_uses_the_smaller_purpose_without_mixing_stages(self):
        from testnet12_tb1_paid_gaps import capacity_limits

        row = dict(EXEC=[40, 20, 20, 16], PANEL=[48, 4, 12, 16])
        result = capacity_limits([row])
        self.assertEqual(result["smallerPurposeTotal"]["max"], 80)
        self.assertEqual(result["commonByStage"]["complaint"]["max"], 40)
        self.assertEqual(result["pooledUpperBound"], dict(fourContestedDealers=1, independentMaxima=0))
        for invalid in ([], [dict(row, PANEL=[48, 4, 12])], [dict(row, EXEC=[True, 4, 12, 16])]):
            with self.assertRaises(ValueError):
                capacity_limits(invalid)
