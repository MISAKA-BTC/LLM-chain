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

    @patch('testnet12_tb1_edge_runtime.SETUP_SECONDS', 6600)
    @patch('testnet12_tb1_edge_runtime.DRIVE_SECONDS', 8955)
    def test_watch_counts_pre_retry_time_and_preserves_earlier_cut(self):
        from types import SimpleNamespace
        watch = SimpleNamespace(aggregate=SimpleNamespace(start=10.0))
        self.pace = DrivePace.for_watch(watch, 884., 9839., self.rows.__setitem__, initial=False)
        self.sample(0, 557, 3923)
        self.sample(100, 607, 4184)
        row = self.rows['pace-100.json']
        self.assertEqual(row['elapsedMs'], 4184000)
        self.assertEqual(row['setupRemainingMs'], 2416000)
        self.assertEqual(row['driveRemainingMs'], 4771000)
        self.assertEqual(row['preparationMarginMs'], 2416000 - 5220*847)
        self.assertTrue(row['preparationRisk'])
        self.assertIsNone(self.rows['pace-0.json']['preparationRisk'])
        short = DrivePace.for_watch(watch, 884., 7300., self.rows.__setitem__, initial=True)
        self.assertEqual(short.deadline, 7300.)
        for invalid in [885., -1., float('nan'), True]:
            watch.aggregate.start = invalid
            with self.assertRaises(ValueError):
                DrivePace.for_watch(watch, 884., 9839., self.rows.__setitem__, initial=False)
