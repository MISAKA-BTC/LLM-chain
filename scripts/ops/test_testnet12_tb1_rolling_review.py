import unittest

from testnet12_tb1_rolling_review import E, density, read, role_limits, role_scans


def trace(scores):
    return [[None, blue, i//2, i*1000] for i, blue in enumerate(scores)]


class RollingReviewTests(unittest.TestCase):
    def setUp(self):
        self.preview = read(E/"shared-301.json")["sharedSeatsAtLastParent"]["preview"]
        self.limits = role_limits(self.preview)

    def test_stage_limits_and_projection_boundary(self):
        self.assertEqual(self.limits, dict(stageEdges=[48, 16, 16, 16], minimumEdges=96, projectedMaxBlue=137))
        for width in (137, 138):
            result = density(trace([*range(96), width]), self.limits)
            self.assertEqual(result["intervals"], 1)
            self.assertEqual(result["withinProjection"], int(width == 137))
        self.assertIsNone(density(trace(range(96)), self.limits)["blueSpan"])

    def test_exchange_excluded_and_ready_included(self):
        cuts = [16, 64, 80, 96, 112]
        result = role_scans(trace(range(97)), cuts, self.limits)
        self.assertEqual((result["complete"], result["exact"], result["fullStageRoom"]), (1, 1, 1))
        self.assertEqual(result["bodiesWithRoom"]["max"], 96)
        self.assertEqual(role_scans(trace(range(96)), cuts, self.limits)["complete"], 0)

    def test_selected_count_is_not_blue_span(self):
        cuts = [0, 96, 128, 160, 192]
        result = role_scans(trace(range(0, 193, 2)), cuts, self.limits)
        self.assertEqual(result["withRoomWithinBodyProjection"], 1)
        self.assertEqual(result["selectedBodies"]["min"], 96)
        result = role_scans(trace(range(193)), cuts, self.limits)
        self.assertEqual(result["fullStageRoom"], 1)
        self.assertEqual(result["withRoomWithinBodyProjection"], 0)

    def test_missing_anchor_and_insufficient_single_phase(self):
        cuts = [0, 48, 64, 80, 97]
        for missing, exact in ((48, 0), (47, 1)):
            rows = trace(i for i in range(98) if i != missing)
            result = role_scans(rows, cuts, self.limits)
            self.assertEqual(result["exact"], exact)
            self.assertEqual(result["fullStageRoom"], 0)
        self.assertEqual(role_scans(trace(range(98)), cuts, self.limits)["fullStageRoom"], 1)

    def test_reject_unordered_and_zero_capacity(self):
        with self.assertRaises(ValueError):
            density(trace([1, 3, 2]), self.limits)
        with self.assertRaises(ValueError):
            role_scans(trace([1, 1]), [0, 1, 2, 3, 4], self.limits)
        self.preview["phases"]["ROLE"][1][4] = 0
        with self.assertRaisesRegex(ValueError, "no complete carrier"):
            role_limits(self.preview)


if __name__ == "__main__":
    unittest.main()
