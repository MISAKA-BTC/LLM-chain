from dataclasses import replace
from itertools import product
import unittest

from testnet12_tb1_service_time import Costs, Measurement, Review, Workload


class ServiceTimeReview(unittest.TestCase):
    workload = Workload("SmolLM2-1.7B", "a"*64, "b"*64, "c"*64, 98, 2)
    costs = Costs(1, 1, 1, 1, 1)
    measurement = Measurement(workload, costs, "d"*64)
    rows = [(None, i, i, 100*i) for i in range(30)]
    plan = dict(EXEC=dict(vssAndFreezeBlue=[1]),
                PANEL=dict(vssAndFreezeBlue=[5], releaseFromDaa=6, deadlineExclusiveDaa=14))

    def observe(self, review):
        for name in ("registration", "allocation", "joined"):
            for lags in product((0, 1), repeat=6):
                check = review.observer(name, lags)
                for generation in range(6):
                    check(0, generation, self.rows, dict(enumerate(range(30))), set(),
                          self.plan, 100, 20)
        return review.report()

    def test_numeric_budget_without_measurement_is_only_a_projection(self):
        result = self.observe(Review(self.costs, {"measured": True}))
        self.assertTrue(result["fitsNumericProjection"])
        self.assertIsNone(result["fitsSuppliedBudget"])

    def test_measurement_must_match_workload_and_costs(self):
        cases = (
            dict(model="Qwen"), dict(artifact_sha256="e"*64), dict(job_input_sha256="e"*64),
            dict(execution_profile_sha256="e"*64), dict(positions=99), dict(generated_tokens=3),
        )
        for change in cases:
            with self.subTest(change=change):
                target = replace(self.workload, **change)
                result = self.observe(Review(self.costs, {}, target, self.measurement))
                self.assertFalse(result["measurementMatchesTarget"])
                self.assertIsNone(result["fitsSuppliedBudget"])
        changed_costs = replace(self.costs, final_extra=0)
        result = self.observe(Review(changed_costs, {}, self.workload, self.measurement))
        self.assertIsNone(result["fitsSuppliedBudget"])

    def test_matching_complete_measurement_can_only_pass_historical_test(self):
        result = self.observe(Review(self.costs, {}, self.workload, self.measurement))
        self.assertTrue(result["fitsSuppliedBudget"])
        self.assertFalse(result["publicTimingConfirmed"] or result["signingAuthorized"])

    def test_matching_incomplete_measurement_is_indeterminate(self):
        incomplete = replace(self.costs, final_extra=None)
        result = self.observe(Review(incomplete, {}, self.workload,
                                     replace(self.measurement, costs=incomplete)))
        self.assertIsNone(result["fitsSuppliedBudget"])
        self.assertEqual(result["unmeasured"], ["final_extra"])

    def test_duplicate_path_cannot_fill_coverage(self):
        review = Review(self.costs, {})
        check = review.observer("registration", (0,)*6)
        args = (0, 0, self.rows, dict(enumerate(range(30))), set(), self.plan, 100, 20)
        check(*args)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            check(*args)
