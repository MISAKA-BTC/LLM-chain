import json
import unittest
from copy import deepcopy

import testnet12_tb1_common_search as search
import testnet12_tb1_service_time as timing
from testnet12_tb1_cut_bodies import activation_window
from testnet12_tb1_generation import preview
from testnet12_tb1_generation_candidate import plan, unsigned_trial


class UnsignedSearch(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = json.loads((preview.E/"tb1-calendar-1220.json").read_bytes())

    def test_one_opening_all_histories_and_both_s2_phases(self):
        original = deepcopy(self.data)
        common = search.search(self.data, (316,), timing=timing.retained())
        split = search.search(self.data, (316,), split=True)
        self.assertEqual(original, self.data)
        for result in (common, split):
            self.assertEqual(result["stop"], "witness")
            self.assertFalse(result["accepted"] or result["nativeAdmissionConfirmed"]
                             or result["publicTimingConfirmed"] or result["signingAuthorized"])
            self.assertEqual(result["origins"], dict(registration=[8], allocation=[4], joined=[307], s2=[0, 1]))
            self.assertEqual(result["budget"]["replays"], 256)
            self.assertEqual(result["verification"]["patternsPerTrace"], 64)
            trial = result["candidate"]
            self.assertEqual(trial["successor_windows"], [[136, 143], [144, 152], [284, 316]])
            self.assertEqual([cuts[-1] for cuts in trial["successor"]], [331, 347, 625])
            self.assertEqual(trial["service"], 316)
            # The existing Holder entry cannot install experimental clocks.
            with self.assertRaises(TypeError):
                plan(self.data["identity"], **trial, indexed=self.data["indexed"])
        self.assertEqual(common["candidate"]["windows"], common["candidate"]["successor_windows"])
        self.assertEqual(split["candidate"]["windows"], [[135, 142], [143, 151], [284, 316]])
        self.assertEqual(common["verification"]["ruleId"], split["verification"]["ruleId"])
        self.assertNotEqual(common["candidate"]["initial"], split["candidate"]["initial"])
        self.assertNotEqual(common["verification"]["dutyAssignment"], split["verification"]["dutyAssignment"])
        self.assertNotEqual(common["verification"]["reviewPacketSha256"], split["verification"]["reviewPacketSha256"])
        self.assertEqual(common["verification"]["minIntakeMs"], dict(registration=21944, allocation=183340, joined=151839))

        measured = common["verification"]["timeBudget"]
        self.assertEqual((measured["costsMs"]["producer"], measured["costsMs"]["inventory_and_replay"]), (11157, 13500))
        self.assertEqual(measured["traces"]["registration"]["minima"]["original"]["slackMs"], 10787)
        self.assertEqual(measured["traces"]["joined"]["minima"]["approval"]["slackMs"], 126505)
        self.assertTrue(measured["fitsHistoricalLowerBound"])
        self.assertIsNone(measured["fitsSuppliedBudget"])
        self.assertEqual(len(measured["unmeasured"]), 3)
        self.assertFalse(measured["publicTimingConfirmed"] or measured["signingAuthorized"])

    def test_slower_worker_cannot_reselect_a_calendar(self):
        costs = timing.Costs(267188, 267188, 0, 0, 0)
        result = search.search(self.data, (316,), timing=(costs, dict(run="sensitivity")))
        self.assertEqual(result["origins"]["registration"], [8])
        report = result["verification"]["timeBudget"]
        self.assertEqual(report["traces"]["registration"]["misses"]["original"], 384)
        self.assertEqual(report["traces"]["allocation"]["misses"]["approval"], 160)
        self.assertFalse(report["fitsHistoricalLowerBound"] or report["fitsSuppliedBudget"])

    def test_approval_and_final_cannot_spend_the_same_interval(self):
        rows = [(None, i, i, i*100) for i in range(10)]
        costs = timing.Costs(100, 300, 0, 0, 200)
        self.assertEqual(timing.panel_slots(rows, 1, 8, set(), 0, costs), (300, 200))
        self.assertEqual(timing.panel_slots(rows, 1, 8, {8}, 0, costs), (200, 100))
        self.assertEqual(timing.panel_slots(rows, 1, 8, {5}, 0, costs), (200, 100))
        self.assertEqual(timing.panel_slots(rows, 1, 8, {3, 4, 5, 6}, 0, costs), (None, None))
        with self.assertRaisesRegex(ValueError, "incomplete"):
            timing.Review(costs, {}).report()
        for invalid in (True, -1, 1.5):
            with self.assertRaises(ValueError):
                timing.Costs(100, 100, invalid, 0, 0)

    def test_incoming_release_controls_activation_ceiling(self):
        current = dict(EXEC=dict(releaseFromDaa=135, deadlineExclusiveDaa=142),
                       ROLE=dict(releaseFromDaa=284, deadlineExclusiveDaa=316))
        self.assertEqual(activation_window(current, 316, 0), (316, 451))
        self.assertEqual(activation_window(current, 316, 0, 452), (316, 452))
        self.assertEqual(activation_window(current, 316, 0, 449), (316, 449))

    def test_finite_search_and_signed_window_guards(self):
        for services in ([], [316]*9, [True], [369]):
            with self.assertRaises(ValueError):
                search.search(self.data, services)
        with self.assertRaises(ValueError):
            search.search(self.data, max_groups=search.MAX_GROUPS+1)
        trial = deepcopy(self.data["trials"]["early"])
        for role in ([312, 345], [313, 345], [312, 343]):
            windows = trial["windows"][:2] + [role]
            with self.assertRaisesRegex(ValueError, "changed trial window"):
                unsigned_trial(self.data["identity"], **trial, service=368, successor_windows=windows,
                               indexed=self.data["indexed"])
        result = search.search(self.data, (368,), split=True)
        self.assertEqual(result["stop"], "subset_exhausted")
        self.assertIsNone(result["candidate"])
