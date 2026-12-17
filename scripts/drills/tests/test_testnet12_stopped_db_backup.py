"""Tiny cold-copy fixtures only. Never control a service or open a database."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch, Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import testnet12_stopped_db_backup as backup
from testnet12_offline_db_migration import verify_tree


class ColdBackup(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.parent = Path(tmp.name).resolve()
        self.db = self.parent / 'live'
        for store in ('meta', 'consensus/consensus-1', 'utxoindex'):
            root = self.db / store
            root.mkdir(parents=True)
            (root / 'LOCK').touch()
            (root / 'CURRENT').write_bytes(b'MANIFEST-1\n')
            (root / 'MANIFEST-1').write_bytes(b'contents')
        self.state = dict(InactiveEnterTimestampMonotonic='1', bootSha256='a'*64)
        self.space = self.enterContext(patch.object(backup.shutil, 'disk_usage', return_value=Mock(free=80 << 30)))

    def run_copy(self):
        return backup.capture('misaka-t12-seat5.service', self.db, self.parent, 64 << 30)

    def test_all_units_and_migration_reader(self):
        with patch.object(backup, 'stopped', return_value=self.state):
            for unit in backup.UNITS:
                dest, receipt = backup.capture(unit, self.db, self.parent, 64 << 30)
                raw = (dest / 'files.json').read_bytes()
                self.assertEqual(receipt['manifestSha256'], hashlib.sha256(raw).hexdigest())
                self.assertEqual(json.loads((dest / 'verified.json').read_bytes()), receipt)
                self.assertEqual(verify_tree(dest / 'datadir', json.loads(raw)), receipt['bytes'])
                self.assertFalse(receipt['deploymentAuthorized'])
                self.assertFalse((dest / 'datadir/meta/CURRENT').samefile(self.db / 'meta/CURRENT'))

    def test_restart_during_copy_or_verification(self):
        for when in (1, 2):
            with patch.object(backup, 'stopped', side_effect=[self.state]*when + [dict(InactiveEnterTimestampMonotonic='2')]):
                with self.assertRaisesRegex(ValueError, 'restarted'):
                    self.run_copy()
        self.assertFalse(list(self.parent.glob('*/verified.json')))

    def test_mutation_after_copy(self):
        def observe(unit, db):
            if list(self.parent.glob('stopped-database.*')):
                (db / 'meta/CURRENT').write_bytes(b'MANIFEST-2\n')
            return self.state
        with patch.object(backup, 'stopped', side_effect=observe), self.assertRaisesRegex(ValueError, 'copy differs'):
            self.run_copy()
        self.assertFalse(list(self.parent.glob('*/verified.json')))

    def test_reserve_before_and_during_copy(self):
        with patch.object(backup, 'stopped', return_value=self.state):
            for samples in ([64], [80, 64]):
                self.space.side_effect = [Mock(free=n << 30) for n in samples]
                with self.assertRaisesRegex(ValueError, 'low space'):
                    self.run_copy()
            with self.assertRaisesRegex(ValueError, 'insufficient reserve'):
                backup.capture('misaka-t12-seat5.service', self.db, self.parent, 12 << 30)
        self.assertFalse(list(self.parent.glob('*/verified.json')))

    def test_missing_store_lock_or_indirect_path(self):
        with self.assertRaisesRegex(ValueError, 'unsafe backup parent'):
            backup.capture(backup.UNITS[0], self.db, self.db, 64 << 30)
        lock = self.db / 'utxoindex/LOCK'
        lock.unlink()
        with self.assertRaisesRegex(ValueError, 'missing store'):
            backup.inventory(self.db)
        lock.symlink_to(self.db / 'meta/LOCK')
        with self.assertRaisesRegex(ValueError, 'unexpected database entry'):
            backup.inventory(self.db)

    def test_active_failed_or_open(self):
        unit = backup.UNITS[0]
        (self.parent / 'before.json').write_text(json.dumps(dict(unit=unit)))
        self.enterContext(patch.object(backup, 'DB', self.db))
        self.enterContext(patch.object(backup, 'ROOT', self.parent))
        output = self.enterContext(patch.object(backup.subprocess, 'check_output'))
        lock = self.enterContext(patch.object(backup.subprocess, 'run'))
        stopped = 'LoadState=loaded\nActiveState=inactive\nMainPID=0\nResult=success\nExecMainStatus=0\nInactiveEnterTimestampMonotonic=123'
        for old, new in [('inactive','active'), ('success','signal'), ('MainPID=0','MainPID=42')]:
            output.return_value = stopped.replace(old, new)
            with self.assertRaisesRegex(ValueError, 'normally stopped'):
                backup.stopped(unit, self.db)
        lock.assert_not_called()
        output.return_value = stopped
        for code, err in [(0,b''), (1,b'error'), (2,b'')]:
            lock.return_value = Mock(returncode=code, stderr=err)
            with self.assertRaisesRegex(ValueError, 'in use'):
                backup.stopped(unit, self.db)
        lock.return_value = Mock(returncode=1, stderr=b'')
        with patch.object(backup, 'BOOT', self.parent/'before.json'):
            self.assertEqual(backup.stopped(unit, self.db)['InactiveEnterTimestampMonotonic'], '123')
