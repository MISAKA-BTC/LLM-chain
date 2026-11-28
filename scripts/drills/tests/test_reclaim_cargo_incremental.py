import fcntl
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from reclaim_cargo_incremental import reclaim


class IncrementalReclaimTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve() / 'target/debug/incremental'
        self.crate = self.root / 'example-abc'
        self.crate.mkdir(parents=True)
        self.guard = self.root.parent / '.cargo-lock'
        self.guard.touch()
        self.finished = self.crate / 's-ab-12-done'
        self.finished.mkdir()
        (self.crate / 's-ab-12.lock').touch()
        self.working = self.crate / 's-ac-13-working'
        self.working.mkdir()
        self.binary = self.root.parent / 'example'
        self.binary.touch()

    def test_pressure_removes_only_finished_session(self):
        with patch('reclaim_cargo_incremental.shutil.disk_usage', side_effect=[
            SimpleNamespace(free=n) for n in (10, 10, 30)
        ]):
            report = reclaim(self.root, 20, 25)
        self.assertEqual(report['status'], 'recovered')
        self.assertFalse(self.finished.exists())
        self.assertTrue(self.working.is_dir())
        self.assertTrue(self.binary.exists())

    def test_locked_or_sufficient_keeps_sessions(self):
        with patch('reclaim_cargo_incremental.shutil.disk_usage', return_value=SimpleNamespace(free=30)):
            self.assertEqual(reclaim(self.root, 20, 25)['status'], 'sufficient')
        with patch('reclaim_cargo_incremental.shutil.disk_usage', return_value=SimpleNamespace(free=10)):
            for lock, status in ((self.guard, 'cargo-busy'), (self.crate / 's-ab-12.lock', 'insufficient')):
                with lock.open('r+b') as handle:
                    fcntl.flock(handle, fcntl.LOCK_EX)
                    self.assertEqual(reclaim(self.root, 20, 25)['status'], status)
                    self.assertTrue(self.finished.exists())
