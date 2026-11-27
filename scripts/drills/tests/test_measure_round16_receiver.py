import contextlib
import io
import json
import sys
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import measure_round16_receiver as monitor


class ReceiverCapacityTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        self.args = SimpleNamespace(source=root / 'archive', receiver=root / 'receiver', log=root / 'phase.log',
                                    binary=root / 'test', phase='verify')
        self.args.source.mkdir()
        self.args.receiver.mkdir()

    def run_worker(self, receiver_sizes, *, archive_bytes=0, log_bytes=4096, free=14 << 30):
        args = self.args
        sizes = iter(receiver_sizes)

        def usage(path):
            value = next(sizes) if path == args.receiver else archive_bytes
            if isinstance(value, OSError):
                raise value
            return value

        def spawn(command, **options):
            options['stdout'].write('x' * log_bytes + '\ntest result: ok. 1 passed; 0 failed\n')
            options['stdout'].flush()
            return SimpleNamespace(poll=lambda: 0, wait=lambda: 0)

        output = io.StringIO()
        with patch.object(monitor.shutil, 'disk_usage', return_value=SimpleNamespace(free=free)), \
                patch.object(monitor, 'allocated', side_effect=usage), \
                patch.object(monitor.subprocess, 'Popen', side_effect=spawn), contextlib.redirect_stdout(output):
            result = monitor.measure(args)
        return result, json.loads(output.getvalue())

    def test_fast_exit_counts_final_allocation_and_log(self):
        status, report = self.run_worker([0, 8192])
        self.assertEqual(status, 0)
        self.assertEqual(report['samples'], 2)
        self.assertGreater(report['peakLogAllocatedBytes'], 0)
        self.assertEqual(report['peakCombinedAllocatedBytes'], 8192 + report['peakLogAllocatedBytes'])

    def test_terminal_growth_fails_even_when_worker_passes(self):
        status, report = self.run_worker([0, 30_000_000_001])
        self.assertEqual(status, 1)
        self.assertEqual(report['stop'], 'storage cap')

    def test_combined_cap_includes_external_log(self):
        status, report = self.run_worker([0, 30_000_000_000], archive_bytes=30_000_000_000)
        self.assertEqual(status, 1)
        self.assertGreater(report['peakCombinedAllocatedBytes'], 60_000_000_000)

    def test_unreadable_terminal_usage_does_not_pass_on_earlier_sample(self):
        status, report = self.run_worker([0, PermissionError('cannot measure')])
        self.assertEqual(status, 1)
        self.assertIn('incomplete allocation measurement', report['stop'])

    def test_floor_refuses_before_opening_output(self):
        with self.assertRaisesRegex(ValueError, 'floor'):
            self.run_worker([], free=12 << 30)
        self.assertFalse(self.args.log.exists())
