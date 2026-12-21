import subprocess
from pathlib import Path
import unittest
from unittest.mock import MagicMock, patch
import testnet12_vps_build as vps


class Build(unittest.TestCase):
    def setUp(self):
        self.unit = vps.cold.UNITS[0]
        self.run = self.replace(vps.sp, 'run')
        self.proc = self.replace(vps.sp, 'Popen')
        self.proc.return_value.poll.return_value = 0
        self.proc.return_value.returncode = 0
        self.state = self.replace(vps, 'state')
        self.state.return_value = 'active'
        self.closed = self.replace(vps.cold, 'stopped')
        self.closed.return_value = dict(InactiveEnterTimestampMonotonic=1)
        self.root = self.replace(vps.cold, 'ROOT')
        self.root.__truediv__.return_value.read_bytes.return_value = vps.json.dumps(dict(unit=self.unit))

    def replace(self, obj, name):
        return self.enterContext(patch.object(obj, name, MagicMock()))

    def execute(self, *signals):
        return vps.build(self.unit, ['cargo', 'build'], signals)

    def actions(self):
        return [c.args[0][1] for c in self.run.call_args_list]

    def test_success(self):
        self.assertEqual(self.execute(), 0)
        self.assertEqual(self.actions(), ['stop', 'start'])
        self.assertEqual(self.closed.call_count, 2)

    def test_inactive(self):
        self.state.return_value = 'inactive'
        self.assertEqual(self.execute(), 0)
        self.run.assert_not_called()

    def test_failure(self):
        self.proc.return_value.returncode = 101
        self.assertEqual(self.execute(), 101)
        self.assertEqual(self.actions(), ['stop', 'start'])

    def test_open_database(self):
        self.closed.side_effect = ValueError
        with self.assertRaises(ValueError):
            self.execute()
        self.proc.assert_not_called()
        self.assertEqual(self.actions(), ['stop', 'start'])

    def test_cancel(self):
        self.assertEqual(self.execute(15), 143)
        self.proc.assert_not_called()
        self.assertEqual(self.actions(), ['stop', 'start'])

    def test_wrong_host(self):
        self.unit = vps.cold.UNITS[1]
        with self.assertRaises(ValueError):
            self.execute()
        self.run.assert_not_called()

    def test_unexpected_restart(self):
        self.proc.return_value.poll.return_value = None
        with patch.object(vps.os, 'killpg') as terminate, self.assertRaises(ValueError):
            self.execute()
        terminate.assert_called_once()
        self.assertEqual(self.actions(), ['stop', 'start'])


class BuildJobs(unittest.TestCase):
    def test_parallelism_with_recovery_reserve(self):
        script = Path(__file__).with_name('testnet12_vps_jobs.sh')
        for cores, mib, expected in ((8, 19456, 8), (8, 18432, 8), (8, 13312, 4),
                                     (8, 8192, 1), (3, 21504, 3), (8, 8191, None)):
            with self.subTest(cores=cores, available_mib=mib):
                result = subprocess.run(
                    ['bash', '-euc', 'source "$1"; build_job_limit "$2" "$3"',
                     'test', str(script), str(cores), str(mib * 1024)],
                    capture_output=True, text=True,
                )
                self.assertEqual(result.returncode, 1 if expected is None else 0, result.stderr)
                self.assertEqual(result.stdout.strip(), '' if expected is None else str(expected))

    def test_release_uses_previous_peak_and_never_exceeds_effective_cpus(self):
        script = Path(__file__).with_name('testnet12_vps_jobs.sh')
        for cores, available, drop, expected in (
            (8, 22528, 12500, 5), (8, 22527, 12500, 4), (8, 24576, 16000, 4),
            (8, 24576, 17000, 2), (3, 25000, 14000, 3), (8, 19456, 14000, 1), (8, 22767, 12593, 5), (8, 22866, 12581, 5),
            (8, 19455, 14000, None), (8, 24576, 0, None), (0, 24576, 14000, None),
        ):
            with self.subTest(cores=cores, available=available, drop=drop):
                result = subprocess.run(
                    ['bash', '-euc', 'source "$1"; release_retry_jobs "$2" "$3" "$4"',
                     'test', str(script), str(cores), str(available * 1024), str(drop * 1024)],
                    capture_output=True, text=True,
                )
                self.assertEqual(result.returncode, 1 if expected is None else 0, result.stderr)
                self.assertEqual(result.stdout.strip(), '' if expected is None else str(expected))

    def test_heavy_phase_preserves_space_for_one_large_compiler(self):
        script = Path(__file__).with_name('testnet12_vps_jobs.sh')
        for phase, available_kib, jobs in (
            ('regression', 18719064, None), ('regression', 19456 * 1024, 1),
            ('archive-test', 22767 * 1024, 3), ('archive-reader', 32768 * 1024, 8),
            ('light', 18719064, 7), ('unknown', 32768 * 1024, None),
        ):
            with self.subTest(phase=phase, available_kib=available_kib):
                result = subprocess.run(
                    ['bash', '-euc', 'source "$1"; build_job_limit 8 "$2" "$3"',
                     'test', str(script), str(available_kib), phase],
                    capture_output=True, text=True,
                )
                self.assertEqual(result.returncode, 1 if jobs is None else 0, result.stderr)
                self.assertEqual(result.stdout.strip(), '' if jobs is None else str(jobs))
