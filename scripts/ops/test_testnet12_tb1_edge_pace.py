import unittest
from unittest.mock import patch

from testnet12_tb1_edge_runtime import DrivePace


class TimingTest(unittest.TestCase):
    def setUp(self):
        self.rows = {}
        self.pace = DrivePace(10, 7165, self.rows.__setitem__)

    def sample(self, n, daa, seconds, generation=1):
        self.pace.sample(dict(sink=str(n), blue=n+500, daa=daa, timestamp=n*120000),
                         generation, n, 10+seconds)

    @patch('testnet12_tb1_edge_runtime.SETUP_SECONDS', 5400)
    def test_includes_preparation_and_machine_time(self):
        self.sample(0, 454, 1800)
        self.sample(50, 479, 1900)
        self.sample(100, 504, 2100)
        self.assertEqual(len(self.rows), 2)
        row = self.rows['pace-100.json']
        self.assertEqual(row['intervalMs'], 300000)
        self.assertEqual(row['simulatedMs'], 12000000)
        self.assertEqual(row['projectedPrepareElapsedMs'], 7800000)
        self.assertEqual(row['setupRemainingMs'], 3300000)
        self.assertEqual(row['driveRemainingMs'], 5055000)
        self.assertTrue(row['diagnosticOnly'])
        self.assertFalse(row['qualification'])

    @patch('testnet12_tb1_edge_runtime.SETUP_SECONDS', 5400)
    def test_no_daa_progress_and_early_generation_change(self):
        self.sample(0, 454, 1800)
        self.sample(14, 454, 1900, 2)
        self.assertIsNone(self.rows['pace-14.json']['projectedPrepareElapsedMs'])
        self.sample(33, 1454, 5401, 3)
        self.assertIsNone(self.rows['pace-33.json']['projectedPrepareElapsedMs'])
        self.assertEqual(self.rows['pace-33.json']['setupRemainingMs'], -1000)
        with self.assertRaises(ValueError):
            self.sample(34, 1455, 5400, 3)

    @patch('testnet12_tb1_edge_runtime.SETUP_SECONDS', 3000)
    def test_initial_forecast_is_bounded_by_initial_intake(self):
        self.pace = DrivePace(10, 7165, self.rows.__setitem__, initial=True)
        self.sample(0, 153, 1000)
        self.sample(100, 203, 1200)
        row = self.rows['pace-100.json']
        self.assertEqual(row['prepareDaa'], 275)
        self.assertEqual(row['setupRemainingMs'], 1800000)
        self.assertEqual(row['projectedPrepareElapsedMs'], 1488000)
        self.assertFalse(row['qualification'])
        self.sample(250, 276, 1450)
        self.assertIsNone(self.rows['pace-250.json']['projectedPrepareElapsedMs'])

    @patch('testnet12_tb1_edge_runtime.SETUP_SECONDS', 3000)
    def test_paired_measurement_is_a_snapshot_not_a_grant(self):
        counts = dict(commands=0, advanceMs=0)
        self.pace = DrivePace(10,7165,self.rows.__setitem__,setup_clock=counts)
        self.sample(0,153,1050)
        counts.update(commands=200,advanceMs=6000000)
        self.sample(100,203,1200)
        self.assertEqual(self.rows['pace-0.json']['pairedClock']['commands'],0)
        current=self.rows['pace-100.json']
        self.assertEqual(current['pairedClock'],counts)
        self.assertEqual(current['remainingMeanMsPerDaaExclusive'],dict(numerator=1800000,denominator=1251))
        self.assertFalse(current['qualification'])
        self.sample(200,1000,3000)
        self.assertIsNone(self.rows['pace-200.json']['remainingMeanMsPerDaaExclusive'])
        self.sample(300,1454,3100)
        self.assertIsNone(self.rows['pace-300.json']['remainingMeanMsPerDaaExclusive'])

    def test_completed_buckets_preserve_earlier_snapshot(self):
        self.sample(0, 153, 900)
        for i in range(100):
            self.pace.completed_step(bool(i & 1), bool(i & 2), range(0, 80, 10))
        self.sample(100, 203, 1000)
        self.pace.completed_step(True, False, range(8))
        self.sample(101, 204, 1001, generation=2)
        self.assertEqual(self.rows['pace-0.json']['completedSteps'], {})
        groups = self.rows['pace-100.json']['completedSteps']
        self.assertEqual(set(groups), {'quiet', 'send', 'quiet+receipt', 'send+receipt'})
        for row in groups.values():
            self.assertEqual(row['count'], 25)
            self.assertEqual(sum(v for k,v in row.items() if k.endswith('Ns')), 1750)
        last = self.rows['pace-101.json']
        self.assertEqual(last['completedSteps']['send']['advanceNs'], 251)
        self.assertTrue(last['diagnosticOnly'])
        self.assertFalse(last['qualification'])
