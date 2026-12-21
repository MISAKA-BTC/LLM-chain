from copy import deepcopy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import testnet12_build_timings as timings
from testnet12_compare_node_builds import compare


def artifact(name, kind, fresh):
    return json.dumps(dict(reason='compiler-artifact', package_id='path+file:///test#' + name,
                           target=dict(name=name, kind=[kind]), fresh=fresh)).encode() + b'\n'


class Timings(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.output = root / 'report.json'
        self.cargo = root / 'cargo'
        self.command = [sys.executable, '-B', timings.__file__, '--case', 'commit-only',
                        '--commit', 'a' * 40, '--output', self.output]

    def test_arrivals_and_repeated_package(self):
        lines = [artifact('lib', 'lib', True), artifact('node', 'custom-build', False),
                 artifact('node', 'bin', False), b'{"reason":"build-finished","success":true}']
        with patch.object(timings.time, 'monotonic', side_effect=[11, 13, 22]):
            report = timings.collect(lines, 10)
        self.assertEqual(report['fresh_count'], 1)
        self.assertEqual(report['rebuilt_count'], 2)
        self.assertTrue(report['cargo_success'])
        last = report['artifacts'][-1]
        self.assertEqual(last['received_seconds'], 12)
        self.assertEqual(last['gap_seconds'], 9)
        self.assertEqual(last['kind'], ['bin'])

    def test_only_count_linkers_under_the_node_binary(self):
        def process(pid, name, parent, args=b''):
            path = self.output.parent/str(pid)
            path.mkdir()
            (path/'status').write_text(f'PPid: {parent}\n')
            (path/'comm').write_text(name)
            (path/'cmdline').write_bytes(args)
        process(10, 'rustc', 1, b'--crate-name\0kaspad_lib\0--crate-type\0lib')
        process(11, 'ld', 10)
        process(12, 'rustc', 1, b'--crate-name\0kaspad\0--crate-type\0bin')
        process(13, 'cc', 12)
        process(14, 'rust-lld', 13)
        for stop, want in [(12, (False, False)), (14, (True, False)), (16, (True, True))]:
            self.assertEqual(timings.node_processes(self.output.parent, range(10, stop)), want)

    def test_node_rejects_mixed_and_stale_artifacts(self):
        self.cargo.write_text('#!/bin/sh\necho kaspad 1.1.0 old\n')
        self.cargo.chmod(0o700)
        binary = dict(kind=['bin'], name='kaspad', executable=str(self.cargo))
        report = dict(artifacts=[binary], cargo_success=True, invalid_lines=0)
        with self.assertRaisesRegex(ValueError, 'version'):
            timings.node_artifact(report, 'a'*40, self.cargo)
        report['artifacts'].append(dict(binary, name='misaka'))
        with self.assertRaisesRegex(ValueError, 'only'):
            timings.node_artifact(report, 'a'*40, self.cargo)

    def test_replay(self):
        result = subprocess.run(self.command + ['--elapsed-seconds', '4.5', '--exit-code', '0'],
                                input=artifact('node', 'bin', True) + b'noise\n{"reason":"compiler-artifact"}\n',
                                capture_output=True, check=True)
        report = json.loads(self.output.read_bytes())
        self.assertEqual(report['elapsed_seconds'], 4.5)
        self.assertEqual(report['invalid_lines'], 2)
        self.assertIsNone(report['cargo_success'])
        self.assertNotIn('received_seconds', report['artifacts'][0])
        self.assertEqual(result.stderr, b'noise\n')

    def fake_build(self, body):
        self.cargo.write_text(f'#!{sys.executable}\nimport sys, os, signal\n'
                              "assert sys.argv[1:] == ['build', '--message-format=json-render-diagnostics', '--timings']\n"
                              + body)
        self.cargo.chmod(0o700)
        return subprocess.run(self.command + ['--', self.cargo, 'build', '--timings'],
                              capture_output=True, timeout=10)

    def test_failure_preserves_stderr_and_code(self):
        result = self.fake_build("print('diagnostic', file=sys.stderr)\n"
                                 """print('{"reason":"build-finished","success":false}')\n"""
                                 "sys.exit(101)\n")
        self.assertEqual(result.stderr, b'diagnostic\n')
        self.assertEqual(result.returncode, 101)
        report = json.loads(self.output.read_bytes())
        self.assertEqual(report['exit_code'], 101)
        self.assertFalse(report['cargo_success'])
        self.assertGreater(report['elapsed_seconds'], 0)

    def test_wrapper_cancellation_waits_for_child(self):
        result = self.fake_build('os.kill(os.getppid(), signal.SIGTERM)\n'
                                 'signal.pause()')
        self.assertEqual(result.returncode, 143)
        self.assertEqual(json.loads(self.output.read_bytes())['returncode'], -15)

    def test_success(self):
        payload = artifact('node', 'bin', False) + b'{"reason":"build-finished","success":true}\n'
        result = self.fake_build(f'sys.stdout.buffer.write({payload!r})')
        self.assertEqual(result.returncode, 0)
        report = json.loads(self.output.read_bytes())
        self.assertTrue(report['cargo_success'])
        self.assertLessEqual(report['artifacts'][0]['received_seconds'], report['elapsed_seconds'])

    def test_signal(self):
        result = self.fake_build('os.kill(os.getpid(), signal.SIGTERM)')
        self.assertEqual(result.returncode, 143)
        self.assertEqual(json.loads(self.output.read_bytes())['returncode'], -15)

    def test_existing_output_prevents_launch(self):
        self.output.write_text('prior')
        result = self.fake_build("print('launched', file=sys.stderr)")
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn(b'launched', result.stderr)
        self.assertEqual(self.output.read_text(), 'prior')


class Comparison(unittest.TestCase):
    def setUp(self):
        context = dict(source='/checkout', target='/target', cargo='cargo', rustc='rustc',
                       tree='a'*40, consensus_tree='b'*40, jobs='4', host_sha256='a'*64,
                       flags_sha256='b'*64, probe_sha256='c'*64, cargo_lock='d'*64)
        libraries = ['kaspa_utils', 'kaspa_consensus_core', 'kaspa_consensus', 'kaspad_lib']
        lines = [artifact(name, 'lib', True) for name in libraries]
        graph = timings.collect([*lines, artifact('kaspad', 'bin', True)])['artifacts']
        self.before = dict(case='same-source', context=context, command=['cargo', 'build'], exit_code=0,
                           cargo_success=True, invalid_lines=0, elapsed_seconds=1, commit='c'*40,
                           verified_node=dict(version='kaspad 1.1.0 '+'c'*40, sha256='e'*64), artifacts=graph)
        self.after = deepcopy(self.before)
        self.after.update(case='commit-only', commit='d'*40,
                          verified_node=dict(version='kaspad 1.1.0 '+'d'*40, sha256='f'*64))
        for row in self.after['artifacts'][-2:]:
            row['fresh'] = False

    def test_only_node_package_rebuilt(self):
        self.assertEqual(compare(self.before, self.after)['rebuilt'], ['kaspad_lib', 'kaspad'])

    def test_reject_mixed_conditions_or_rebuilt_shared_dependencies(self):
        for key, value in [('tree', 'f'*40), ('host_sha256', 'b'*64), ('jobs', '2'), ('target', '/other')]:
            current = deepcopy(self.after)
            current['context'][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                compare(self.before, current)
        for i in range(3):
            current = deepcopy(self.after)
            current['artifacts'][i]['fresh'] = False
            with self.subTest(i=i), self.assertRaises(ValueError):
                compare(self.before, current)

    def test_reject_incomplete_or_mislabeled_report(self):
        for change in [dict(case='consensus-change'), dict(case='same-source'), dict(exit_code=1),
                       dict(verified_node=self.before['verified_node']), dict(artifacts=self.after['artifacts'][1:])]:
            with self.assertRaises(ValueError):
                compare(self.before, {**self.after, **change})


if __name__ == '__main__':
    unittest.main()
