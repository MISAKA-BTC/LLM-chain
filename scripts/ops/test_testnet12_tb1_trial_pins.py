from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch
import os

from testnet12_tb1_trial_pins import Inventory, stamp


class Pins(TestCase):
    def setUp(self):
        root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.base = root/'a'
        self.file = self.base/'b'/'node'
        self.file.parent.mkdir(parents=True)
        self.file.write_bytes(b'fixed')
        self.pins = {self.file: stamp(self.file.lstat())}
        self.inventory = Inventory(self.pins)
        self.inventory.verify()

    def test_same_data_replaced(self):
        self.file.rename(self.file.with_name('previous'))
        self.file.write_bytes(b'fixed')
        with self.assertRaises(ValueError):
            self.inventory.verify()

    def test_reparent_original(self):
        new = self.base.with_name('next')
        new.mkdir()
        self.file.parent.rename(new/'b')
        self.base.rename(self.base.with_name('old'))
        new.rename(self.base)
        with self.assertRaises(ValueError):
            self.inventory.verify()

    def test_linked_ancestor(self):
        new = self.base.with_name('next')
        self.base.rename(new)
        self.base.symlink_to(new)
        with self.assertRaises(ValueError):
            self.inventory.verify()
        with self.assertRaises(ValueError):
            Inventory(self.pins)

    def test_changed_during_read(self):
        real_stat = os.stat
        def replace(*args, **kwargs):
            row = real_stat(*args, **kwargs)
            if kwargs.get('dir_fd') is not None:
                new = self.base.with_name('next')
                self.base.rename(new)
                self.base.symlink_to(new)
            return row
        with patch.object(os, 'stat', replace), self.assertRaises(ValueError):
            self.inventory.verify()

    def test_bad_paths(self):
        for p in (Path('relative'), self.base/'..'/'a'/'b'/'node'):
            with self.assertRaises(ValueError):
                Inventory({p: next(iter(self.pins.values()))})
        with self.assertRaises(ValueError):
            Inventory({})


class Limits(TestCase):
    def test_first_edge316_is_a_first_job_with_normal_duration(self):
        import testnet12_tb1_trial_limits as limits
        parent = Path(limits.__file__).resolve().parents[3] / 'driver/first19/trial.py'
        self.assertEqual(limits._profile(parent, limits.SINGLE), (3000,7200))
        self.assertEqual(limits.source_commit(parent, limits.SINGLE), '2e6e59fbf58ea170c4cf9b20e6190ce03ac59b40')
        self.assertFalse(limits.first_edge316(parent, limits.INITIAL_SCOPE))
        self.assertFalse(limits.first_edge316(parent.with_name('other.py'), limits.SINGLE))
        with patch.object(limits, 'FIRST_EDGE316', True):
            self.assertTrue(limits.calendar_matches(limits.successor_windows(True), True))
            self.assertFalse(limits.calendar_matches(limits.successor_windows(True), False))
            self.assertFalse(limits.calendar_matches(limits.successor_windows(False), True))


    def test_fresh_retry_has_same_source_and_no_longer_deadline(self):
        import testnet12_tb1_trial_limits as limits
        d = Path(limits.__file__).resolve().parents[3] / 'driver'
        retry = d / 'first21/trial.py'
        self.assertTrue(limits.first_edge316(retry, limits.SINGLE))
        self.assertEqual(limits.source_commit(retry, limits.SINGLE),
                         limits.source_commit(d / 'first19/trial.py', limits.SINGLE))
        self.assertEqual(limits._profile(retry, limits.SINGLE, fresh=True), (3000, 7200))
        self.assertFalse(limits.first_edge316(retry.with_name('recover02.py'), limits.SINGLE))
        self.assertFalse(limits.first_edge316(d / 'first22/trial.py', limits.SINGLE))
        self.assertFalse(limits.first_edge316(retry, None))

    def test_initial_observation_uses_original_setup_limit(self):
        import testnet12_tb1_trial_limits as limits
        self.assertEqual(limits._profile('trial.py', 'isolated-first-exec-v1'), (3000, 7200))

    def test_continuity_pair_has_only_one_reviewed_native_commit(self):
        import testnet12_tb1_trial_limits as limits
        parent = Path(limits.__file__).resolve().parents[3] / 'driver/continuity18/trial.py'
        scope = 'approved-continuity18-8100-11100'
        for path, flag in ((parent, None), (parent.with_name("other.py"), scope),
                           (parent, "approved-edge163-6600-9000")):
            self.assertEqual(limits._profile(path, flag), (5400, 7200))
            self.assertEqual(limits.source_commit(path, flag), 'cada65240507aecae911cebb31ca8ae23443291b')
        self.assertEqual(limits.source_commit(parent, scope), 'a8144cc6ac33ce8b4f04fd805e6e1dee8fe7077c')
        self.assertEqual(limits._profile(parent, scope, preflight=True), (8100, 11100))
        self.assertEqual(limits._profile(parent, scope, fresh=True), (8100, 11100))
        self.assertEqual(limits._profile(parent.with_name('copy.py'), scope, fresh=True), (5400, 7200))
        self.assertEqual(limits._profile(parent, None, fresh=True), (5400, 7200))
        old = parent.parents[1] / 'continuity17/trial.py'
        for path, legacy in ((parent, 'approved-continuity17-8100-11100'), (old, scope), (old, 'approved-continuity17-8100-11100')):
            self.assertFalse(limits.continuity_candidate(path, legacy))
            self.assertEqual(limits._profile(path, legacy, fresh=True), (5400, 7200))
        for flag in (True, False):
            with self.assertRaisesRegex(ValueError, "exactly one explicit mode"):
                limits._profile(parent, scope, preflight=flag, fresh=flag)

    def test_continuity_calendar_only_moves_successor_panel_opening(self):
        import json
        import testnet12_tb1_trial_limits as limits
        parent = Path(limits.__file__).resolve().parents[3] / 'driver/continuity18/trial.py'
        scope = 'approved-continuity18-8100-11100'
        folder = Path(limits.__file__).parent / 'testnet12_tb1_edge_worker'
        old = json.loads((folder / 'trial.json').read_bytes())
        new = json.loads((folder / 'trial-continuity.json').read_bytes())
        windows = new['successor_windows']
        self.assertEqual(windows, [[156,162],[163,170],[284,316]])
        self.assertEqual(new, dict(old, successor_windows=windows))
        for driver, flag in ((parent, None), (parent.with_name('other.py'), scope)):
            self.assertEqual(limits.successor_windows(limits.continuity_candidate(driver, flag)), old['successor_windows'])
        self.assertTrue(limits.continuity_candidate(parent, scope))
        with patch.object(limits, 'CONTINUITY_PAIR', False):
            self.assertTrue(limits.calendar_matches(old['successor_windows'], True))
            self.assertFalse(limits.calendar_matches(windows, False))
        with patch.object(limits, 'CONTINUITY_PAIR', True):
            self.assertTrue(limits.calendar_matches(windows, False))
            self.assertFalse(limits.calendar_matches(windows, True))
            self.assertFalse(limits.calendar_matches(old['successor_windows'], False))
            self.assertFalse(limits.calendar_matches([[156,162],[163,171],[284,316]], False))
            self.assertFalse(limits.calendar_matches([[156,162],[163.0,170],[284,316]], False))

    def test_duration_exception_matches_both_driver_and_scope(self):
        import testnet12_tb1_trial_limits as limits
        parent = Path(limits.__file__).resolve().parents[3] / 'edge135/retry13/trial.py'
        flag = 'approved-edge163-6600-9000'
        for path, scope in ((parent, None), (parent, 'other'), (parent.with_name('other.py'), flag)):
            self.assertEqual(limits._profile(path, scope), (5400, 7200))
        self.assertEqual(limits._profile(parent, flag), (6600, 9000))


class ProducerStorage(TestCase):
    def test_native_volume_and_attempt(self):
        from types import SimpleNamespace
        from testnet12_tb1_edge_source import retention_room
        quote = 9770922
        volume = SimpleNamespace(f_frsize=1, f_blocks=494384795648, f_bavail=14395969536)
        room = retention_room(volume, quote)
        self.assertEqual(room['reserveBytes'], 24719239750)
        self.assertEqual(room['missingBytes'], 10333041136)
        volume.f_bavail += room['missingBytes']
        self.assertEqual(retention_room(volume,quote)['missingBytes'],0)
        self.assertEqual(retention_room(volume,quote+1)['missingBytes'],1)
        volume.f_blocks = 40<<30
        self.assertEqual(retention_room(volume,quote)['reserveBytes'],8<<30)
        with self.assertRaises(ValueError):
            retention_room(volume,False)


class RetainedFundingSource(TestCase):
    def test_separate_reader_uses_exact_session_only(self):
        import testnet12_tb1_trial_limits as limits
        import testnet12_tb1_job_funds as funds
        base = Path(limits.__file__).resolve().parents[3]
        with patch.object(funds.c.provider, 'COMMIT', 'legacy'):
            for name in ('first20', 'first21'):
                root = base / name / 'isolated-316-2e6e'
                expected = limits.source_commit(base / 'driver' / name / 'trial.py', limits.SINGLE)
                self.assertEqual(funds._retained_source(root), expected)
                self.assertNotEqual(expected, 'legacy')
                self.assertEqual(funds._retained_source(root.with_name('other')), 'legacy')
                self.assertEqual(funds._retained_source(base / 'other' / name / root.name), 'legacy')
            self.assertEqual(funds._retained_source(base / 'first22' / root.name), 'legacy')
