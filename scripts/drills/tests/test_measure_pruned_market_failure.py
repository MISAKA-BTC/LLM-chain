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
    def run_measurement(self, sizes, worker, *, output=b'', **options):
        def start_worker(*args, stdout, **kwargs):
            stdout.write(output)
            return worker

        readings = [SimpleNamespace(free=n) for n in sizes]
        with tempfile.TemporaryDirectory() as tmp, patch.object(fixture.shutil, 'disk_usage', side_effect=readings), \
                patch.object(fixture, 'volume_writer', return_value=nullcontext()), \
                patch.object(fixture, 'private_extent_reader', return_value=lambda _: None), \
                patch.object(fixture.subprocess, 'Popen', side_effect=start_worker):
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

    def test_failure_keeps_completed_economic_checkpoints_even_outside_log_tail(self):
        worker = Mock(returncode=-9)
        worker.poll.return_value = worker.wait.return_value = -9
        case = b'launch economy {"stage":"fresh-ibd","tip":"first"}\n' + b'x' * 4100
        case += b'\nlaunch economy {"stage":"cold-reopen"'
        row = self.run_measurement([100, 100, 98], worker, output=case, fixture='retirement')
        self.assertEqual(row['partialCheckpoints'], [{'stage': 'fresh-ibd', 'tip': 'first'}])
        self.assertNotIn('fresh-ibd', row['logTail'])
        self.assertNotIn('fullEconomicInventory', row)
        self.assertEqual((row['exitCode'], row['measurementExitCode']), (-9, 1))

    def test_only_free_prompt_captures_enter_the_stopped_fixture(self):
        with tempfile.TemporaryDirectory() as tmp:
            paths = [Path(tmp) / (letter * 128 + '.material') for letter in 'ab']
            paths[0].write_bytes(b'FPC1fixture')
            for prefix in (b'MSKF', bytes.fromhex('01000200'), b'FPC1'):
                paths[1].write_bytes(prefix)
                with self.assertRaisesRegex(ValueError, 'FPC1'):
                    fixture.paid_capture_paths(paths, 100)
            paths[1].write_bytes(b'FPC1other')
            self.assertEqual(fixture.paid_capture_paths(paths, 100), paths)
            with self.assertRaisesRegex(ValueError, 'budget'):
                fixture.paid_capture_paths(paths, sum(path.stat().st_size for path in paths))

    def test_gc_cannot_attribute_other_volume_activity_to_unlinking_shared_extents(self):
        def edge(allocated, private):
            return dict(files={'pruned': {'retainedMaterial': [allocated, allocated]}},
                        categoryFilePrivateBytes={'pruned': {'retainedMaterial': private}})

        for before, after, expected in [(0, 0, False), (4096, 4096, False), (8192, 4096, True), (None, None, True)]:
            with self.subTest(before=before, after=after):
                phase = dict(volumeFreeChangeBytes=32768)
                observed = fixture.observe_material_reclaim(edge(8192, before), edge(4096, after), phase)
                self.assertEqual(observed, expected)
                self.assertEqual(phase['retainedMaterialAllocationReleasedBytes'], 4096)
                self.assertEqual(phase['retainedMaterialPrivateReleasedBytes'], None if before is None else before - after)

    def test_admission_failure_has_no_child_exit(self):
        row = self.run_measurement([100, 65], Mock())
        self.assertEqual((row['minimumObservedFreeBytes'], row['peakVolumeUsedIncreaseBytes']), (65, 35))
        self.assertEqual((row['exitCode'], row['measurementExitCode']), (None, 1))
        self.assertIn('requires 80', row['error'])
