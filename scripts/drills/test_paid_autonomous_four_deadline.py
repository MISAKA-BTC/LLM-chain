"""Synthetic paid preflight only. No native process, RPC, signing or launch."""
import json
from pathlib import Path
import subprocess
import sys
from threading import Event
from types import SimpleNamespace
import unittest
from unittest.mock import MagicMock, patch

sys.path.insert(0, str(Path(__file__).resolve().parent / 'tests'))
import test_paid_autonomous_four as fixtures

launch = fixtures.launch


class DeadlineTests(unittest.TestCase):
    def setUp(self):
        self.now = 100.0
        self.enterContext(patch.object(launch, 'time', SimpleNamespace(monotonic=lambda: self.now)))
        self.case = fixtures.PaidFourFixture()
        self.addCleanup(self.case.doCleanups)
        self.case.setUp()

    def test_refuse_expired_or_invalid_controls_before_any_input(self):
        for deadline, workers, error in (
                (100, 1, TimeoutError), (99, 2, TimeoutError), (float('nan'), 1, ValueError),
                (float('inf'), 1, ValueError), (True, 1, ValueError), (None, 2, ValueError),
                (105, True, ValueError), (105, 0, ValueError), (105, 3, ValueError)):
            with self.subTest(deadline=deadline, workers=workers), self.assertRaises(error):
                launch.prepare({}, preparation_deadline=deadline, inspection_workers=workers)

    def test_serial_and_parallel_have_identical_ordered_outputs(self):
        serial, parallel = [], []
        original = self.case.prepare(authority_inspections=serial)
        bounded = self.case.prepare(authority_inspections=parallel, preparation_deadline=101,
                                    inspection_workers=2)
        self.assertEqual(bounded, original)
        self.assertEqual(parallel, serial)
        self.assertEqual(len(parallel), len(self.case.manifest['workers']))

    def test_same_deadline_for_genesis_version_help_and_all_workers(self):
        limits = []
        check = launch._preflight_output

        def timed(command, limit, deadline, **options):
            self.assertEqual(deadline, 120)
            with patch.object(launch.subprocess, 'check_output', wraps=launch.subprocess.check_output) as native:
                result = check(command, limit, deadline, **options)
            limits.append(native.call_args.kwargs['timeout'])
            self.now += 1
            return result

        with patch.object(launch, '_preflight_output', timed):
            self.case.prepare(preparation_deadline=120)
        self.assertEqual(limits, list(range(20, 10, -1)))

    def test_timeout_reaps_child_and_suppresses_native_details(self):
        child = MagicMock()
        child.__enter__.return_value = child
        child.communicate.side_effect = subprocess.TimeoutExpired(['private-path'], 1, output=b'private-output')
        with patch.object(launch.subprocess, 'Popen', return_value=child) as spawn:
            with self.assertRaises(TimeoutError) as error:
                launch.prepare(self.case.manifest, preparation_deadline=101)
        self.assertTrue(error.exception.__suppress_context__)
        self.assertNotIn('private', str(error.exception))
        self.assertIs(spawn.call_args.kwargs['stderr'], subprocess.DEVNULL)
        child.kill.assert_called_once()
        child.wait.assert_called_once()

    def test_batches_overlap_but_never_publish_completion_order(self):
        started, finished = Event(), Event()
        calls = []

        def inspect(command, **options):
            index, flag = command
            self.assertEqual(flag, '--inspect-authority')
            self.assertEqual(options['timeout'], 60)
            calls.append(index)
            if index == 0:
                started.set()
                self.assertTrue(finished.wait(2))
            elif index == 1:
                self.assertTrue(started.wait(2))
                self.assertEqual(set(calls), {0, 1})
                finished.set()
            return json.dumps(index)

        with patch.object(launch.subprocess, 'check_output', inspect):
            reports = launch._authority_reports([[i] for i in range(5)], 200, 2)
            self.assertEqual(list(reports), list(range(5)))

    def test_failed_batch_joins_peer_and_starts_no_later_batch(self):
        ready, finished = Event(), Event()
        calls = []

        def inspect(command, **options):
            calls.append(command[0])
            if command[0] == 0:
                self.assertTrue(ready.wait(2))
                raise subprocess.CalledProcessError(1, ['private-path'], stderr=b'private-error')
            ready.set()
            finished.set()
            return '{}'

        with patch.object(launch.subprocess, 'check_output', inspect):
            with self.assertRaisesRegex(ValueError, 'inspection failed') as error:
                list(launch._authority_reports([[i] for i in range(5)], 101, 2))
        self.assertNotIn('private', str(error.exception))
        self.assertTrue(finished.is_set())
        self.assertCountEqual(calls, [0, 1])

    def test_late_native_result_and_late_final_check_publish_nothing(self):
        def expire(*args):
            self.now = 101
            return True

        for during_inspect in (True, False):
            reports = []
            self.now = 100
            original = launch.independent_worker_funding
            with self.subTest(during_inspect=during_inspect), self.assertRaises(TimeoutError):
                with patch.object(launch, 'independent_worker_funding', original if during_inspect else expire):
                    self.case.prepare(authority_inspections=reports, preparation_deadline=101,
                                      inspect_jobs=expire if during_inspect else None)
            self.assertEqual(reports, [])

    def test_parallel_validation_still_rejects_changed_scope(self):
        reports = []
        with self.assertRaisesRegex(ValueError, 'inspected miner series'):
            self.case.prepare(authority_inspections=reports, preparation_deadline=101,
                              inspection_workers=2, inspect_jobs=lambda jobs: jobs.reverse())
        self.assertEqual(reports, [])


if __name__ == '__main__':
    unittest.main()
