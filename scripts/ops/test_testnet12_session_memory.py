from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest

import testnet12_session_memory as m


def data(pid, rss=1, footprint=2):
    return SimpleNamespace(proc_start_abstime=pid, uuid=bytes([pid]), resident_size=rss, phys_footprint=footprint)


class SessionMemory(unittest.TestCase):
    def setUp(self):
        self.rows = {2: (1, '/python'), 3: (2, '/python'), 4: (2, '/python'),
                     5: (3, '/node'), 6: (3, '/cli'), 7: (3, '/cli')}
        self.start = {pid: data(pid) for pid in self.rows}
        self.end = dict(self.start)
        self.observer = 4
        self.previous = {}

    def summary(self):
        return m.summarize(self.rows, self.rows, self.start, self.end, (2, 3), self.observer,
                           {5}, '/cli', '/node', self.previous, {6})

    def test_tree_excludes_foreign_processes(self):
        self.assertEqual(m.family(self.rows | {8: (1, '/node'), 9: (8, '/cli')}, 2), set(self.rows))
        with self.assertRaises(m.Stopped):
            m.family(self.rows, 1)

    def test_miner_and_nodes_are_separate_from_control(self):
        self.end[5] = data(5, 2 << 30)
        self.end[6] = data(6, 2 << 30)
        row = self.summary()
        self.assertEqual((row['controlRssBytes'], row['controlFootprintBytes']), (4, 8))
        self.assertFalse(row['controlRssAboveGiB'])
        self.assertEqual(row['groups']['miner']['count'], 1)
        self.assertEqual(row['groups']['cli']['count'], 1)
        self.assertEqual(len(row['processes']), 6)
        self.end[7] = data(7, 1 << 30)
        row = self.summary()
        self.assertTrue(row['controlRssAboveGiB'])
        self.assertFalse(row['controlFootprintAboveGiB'])

    def test_missing_role_or_transient_cli_cannot_confirm_allowance(self):
        self.observer = None
        self.assertIsNone(self.summary()['controlRssAboveGiB'])
        self.observer = 4
        del self.end[7]
        self.assertEqual(self.summary()['missingPids'], [7])
        self.assertIsNone(self.summary()['controlFootprintAboveGiB'])

    def test_pid_reuse_or_changed_identity(self):
        self.end[7] = data(8)
        self.assertEqual(self.summary()['missingPids'], [7])
        for pid in (2, 3, 5):
            self.previous = {pid: m.generation(data(8))}
            with self.assertRaises(m.Stopped):
                self.summary()

    def test_unlisted_native_process_cannot_be_supervision(self):
        self.rows[6] = (3, '/node')
        with self.assertRaises(m.Stopped):
            self.summary()

    def test_transition_and_stop(self):
        with TemporaryDirectory() as directory:
            session = object.__new__(m.Session)
            session.root = session.runtime = session.control = Path(directory).resolve()
            session.pins = {}
            (session.runtime / 'active-topology.json').touch()
            self.assertEqual(session.sample()['missing'], 'fleet transition')
            (session.root / 'STOP').symlink_to('missing')
            with self.assertRaises(m.Stopped):
                session.sample()

    def test_receipt_replacement(self):
        with TemporaryDirectory() as directory:
            path = Path(directory).resolve() / 'receipt'
            path.write_text('{}')
            session = object.__new__(m.Session)
            session.pins = {}
            self.assertEqual(session.read(path), {})
            path.write_text('{"different":1}')
            with self.assertRaises(m.Stopped):
                session.read(path)

    def test_worker_source_binding(self):
        import json
        with TemporaryDirectory() as directory:
            session = object.__new__(m.Session)
            session.runtime = Path(directory).resolve()
            session.pins = {}
            session.cli = dict(path='/cli', sha256='a' * 64)
            session.genesis, session.commit = 'b' * 128, 'c' * 40
            root = session.runtime / 'ordinary-workers'
            root.mkdir()
            manifest = dict(genesis=session.genesis, sourceCommit=session.commit, workerBinary=session.cli,
                            workers=[dict(command='mine-paid-series')])
            (root / 'manifest.json').write_text(json.dumps(manifest))
            self.assertEqual(session.workers(), {})
            start = root / 'worker-0-started.json'
            receipt = dict(index=0, pid=42, sourceCommit='d' * 40, executable='/cli', binarySha256='a' * 64)
            start.write_text(json.dumps(receipt))
            with self.assertRaises(ValueError):
                session.workers()
            session.pins = {}
            start.write_text(json.dumps(dict(receipt, sourceCommit=session.commit)))
            self.assertEqual(session.workers(), {42: start.stat().st_mtime_ns})
