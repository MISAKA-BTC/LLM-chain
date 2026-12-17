import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from paid_cycle_capacity import resource_bound


class CycleBounds(unittest.TestCase):
    def measure(self, kind, amount, limit, *, prior=0, hold=None, cycles=36, carried=()):
        spec = dict(resource='test', unit='units', scope='one payer', basis='fixture',
                    kind=kind, prior=prior, capacity=limit, priorObligations=carried,
                    obligations=[dict(arrival='accepted', amount=amount, holdSeconds=hold)])
        return resource_bound(spec, {'accepted': 1}, cycles, 600)

    def test_exclusive_release_and_held_tail(self):
        self.assertEqual(self.measure('stock', 10, 360, hold=21600, cycles=37)['peakUnderScenario'], 360)
        self.assertEqual(self.measure('stock', 10, 360, hold=21601, cycles=37)['status'], 'exceeds')
        tail = self.measure('stock', 10, 360, cycles=37)
        self.assertEqual(tail['status'], 'exceeds-if-tail-persists')
        self.assertEqual(tail['firstStockExcessCycleUnderScenario'], 37)
        self.assertEqual(self.measure('stock', 0, 10, prior=11)['firstStockExcessCycleUnderScenario'], 0)

    def test_initial_debt_drains_and_deficit_accumulates(self):
        self.assertEqual(self.measure('service', 9, 10, prior=15, cycles=30)['endServiceBacklogUnderScenario'], 0)
        self.assertEqual(self.measure('service', 11, 10, prior=15, cycles=30)['endServiceBacklogUnderScenario'], 45)

    def test_releasing_prior_lots_counts_early_peak_and_exact_boundary(self):
        carry = [dict(amount=50, remainingHoldSeconds=600)]
        report = self.measure('stock', 10, 55, hold=1200, cycles=4, carried=carry)
        self.assertEqual(report['priorStockAtCheckpointLowerBound'], 50)
        self.assertEqual(report['peakUnderScenario'], 60)
        self.assertEqual(report['endStockUnderScenario'], 20)
        self.assertEqual(report['peakStockCycleUnderScenario'], 1)
        self.assertEqual(report['firstStockExcessCycleUnderScenario'], 1)
        self.assertEqual(report['status'], 'exceeds')
        self.assertEqual(self.measure(
            'stock', 10, 65, hold=1200, cycles=4,
            carried=[dict(amount=50, remainingHoldSeconds=601)],
        )['firstStockExcessCycleUnderScenario'], 2)

    def test_unresolved_custody_never_counts_as_preapproved_release(self):
        carried = [dict(amount=40, remainingHoldSeconds=None), dict(amount=30, remainingHoldSeconds=600)]
        report = self.measure('stock', 10, 75, hold=600, cycles=10, carried=carried)
        self.assertEqual(report['status'], 'exceeds-if-tail-persists')
        self.assertEqual(report['firstStockExcessCycleUnderScenario'], 1)
        self.assertEqual(report['endStockUnderScenario'], 50)
        self.assertTrue(report['unresolvedTail'])
        unknown = self.measure('stock', 1, 10, hold=600, carried=[dict(amount=None, remainingHoldSeconds=None)])
        self.assertEqual(unknown['status'], 'unknown')

    def test_missing_measurements_are_not_zero_cost_qualifications(self):
        self.assertEqual(self.measure('service', None, 100)['status'], 'unknown')
        self.assertEqual(self.measure('stock', 10, None, hold=600)['status'], 'unknown')
