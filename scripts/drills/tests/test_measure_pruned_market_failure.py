from contextlib import nullcontext
from pathlib import Path
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import Mock, patch
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import measure_pruned_market_fixture as fixture


class FailureMeasurements(TestCase):
    def run_measurement(self, sizes, worker, **options):
        readings = [SimpleNamespace(free=n) for n in sizes]
        with tempfile.TemporaryDirectory() as tmp, patch.object(fixture.shutil, 'disk_usage', side_effect=readings), \
                patch.object(fixture, 'volume_writer', return_value=nullcontext()), \
                patch.object(fixture, 'private_extent_reader', return_value=lambda _: None), \
                patch.object(fixture.subprocess, 'Popen', return_value=worker):
            binary = Path(tmp) / 'fixture'
            binary.touch()
            return fixture.measure(binary, Path(tmp), floor=50, growth=30, **options)

    def test_guard_sample_survives_kill_and_volume_recovery(self):
        worker = Mock(returncode=-9)
        worker.poll.return_value = None
        worker.wait.return_value = -9
        row = self.run_measurement([100, 100, 68, 99], worker)
        worker.kill.assert_called_once()
        self.assertEqual(row['samples'][-1]['volumeFreeBytes'], 68)
        self.assertEqual(row['budgetStopFreeBytes'], 68)
        self.assertEqual(row['minimumObservedFreeBytes'], 68)
        self.assertEqual(row['lastObservedFreeBytes'], 99)
        self.assertEqual(row['peakVolumeUsedIncreaseBytes'], 32)
        self.assertEqual((row['exitCode'], row['measurementExitCode']), (-9, 1))
        self.assertIn('disk budget', row['error'])

    def test_immediate_worker_failure_records_final_volume_and_child_status(self):
        worker = Mock(returncode=17)
        worker.poll.return_value = worker.wait.return_value = 17
        row = self.run_measurement([100, 96, 89], worker)
        self.assertEqual(row['samples'], [])
        self.assertEqual((row['minimumObservedFreeBytes'], row['peakVolumeUsedIncreaseBytes']), (89, 11))
        self.assertEqual((row['exitCode'], row['measurementExitCode']), (17, 1))
        self.assertIn('fixture failed', row['error'])

    def test_admission_failure_has_no_child_exit(self):
        row = self.run_measurement([100, 65], Mock())
        self.assertEqual((row['minimumObservedFreeBytes'], row['peakVolumeUsedIncreaseBytes']), (65, 35))
        self.assertEqual((row['exitCode'], row['measurementExitCode']), (None, 1))
        self.assertIn('requires 80', row['error'])
