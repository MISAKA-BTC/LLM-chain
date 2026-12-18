"""Pair synthetic v8 seat and DB backups without any system service."""
import hashlib
from pathlib import Path
import sys
import unittest
from unittest.mock import patch, Mock

import testnet12_recovery_pair as pair
sys.path.insert(0, str(Path(__file__).resolve().parents[1]/'drills/tests'))
import test_testnet12_stopped_seat as seat_fixture


class RecoveryPair(unittest.TestCase):
    def setUp(self):
        self.fixture = f = seat_fixture.StoppedSeat()
        f.setUp()
        self.addCleanup(f.doCleanups)
        self.unit = pair.launch.IBM
        self.ledger = f.ledger / 'host-ledger-v1'
        self.ledger.write_bytes(b'ledger')
        (f.ledger/'host-ledger-v1.lock').touch()
        self.enterContext(patch.object(pair, 'LEDGER', self.ledger))
        self.enterContext(patch.object(pair.launch, 'OLD', f.tmp))
        self.enterContext(patch.dict(pair.launch.TEMPLATES, {self.unit: pair.sha(f.tmp/'launcher')}))
        systemctl = f.tmp/'systemctl'
        systemctl.write_text(systemctl.read_text().replace('path=$FIXTURE/launcher', 'path=$FIXTURE/start-candidate'))
        (f.tmp/'launcher').rename(f.tmp/'start-candidate')
        result = f.invoke()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.seat = Path(result.stdout.splitlines()[0])
        live = f.network/'datadir'
        for name in ['utxoindex', 'consensus/consensus-1']:
            root = live/name
            root.mkdir(parents=True)
            (root/'LOCK').touch()
            (root/'CURRENT').write_text('test')
        self.enterContext(patch.object(pair.cold, 'DB', live))
        state = dict(bootSha256=hashlib.sha256(b'fixture-boot').hexdigest(), InactiveEnterTimestampMonotonic='1')
        self.stopped = self.enterContext(patch.object(pair.cold, 'stopped', return_value=state))
        with patch.object(pair.cold.shutil, 'disk_usage', return_value=Mock(free=80 << 30)):
            self.db, row = pair.cold.capture(self.unit, live, f.tmp, 12 << 30)
        self.pin = row['manifestSha256']
        self.command = self.enterContext(patch.object(pair.subprocess, 'check_output',
                                        side_effect=lambda args: b'fixture\n' if args[0]=='systemctl' else b''))

    def check(self, expected=None):
        return pair.verify(self.unit, self.db, self.seat, self.pin, expected=expected)

    def test_ordinary_pair_separate_from_original(self):
        import testnet12_mad2_unit as service
        pins = (pair.sha(self.seat/'unit.conf'), pair.sha(self.seat/'launcher'))
        self.enterContext(patch.dict(service.PINS, {self.unit: pins}))
        self.enterContext(patch.object(pair.launch, 'NEW', self.fixture.tmp))
        state = dict(pid=0, generation='one')
        read = self.enterContext(patch.object(service, 'observe', return_value=state))

        def check(**opts):
            return pair.verify(self.unit, self.db, self.seat, self.pin, source=pair.launch.CANDIDATE, **opts)

        result = check()
        self.assertEqual(result['sourceCommit'], pair.launch.CANDIDATE)
        pin = result['pairSha256']
        command = self.command.side_effect
        override = service.ordinary.ROOT / (self.unit + '.d') / service.OVERRIDE
        config = b'fixture\n' + f'\n# {override}\n'.encode() + service.BODY
        self.command.side_effect = lambda args: config if args[0] == 'systemctl' else b''
        self.assertEqual(check(integrated=True), result)
        read.assert_called_with(self.unit, integrated=True)
        self.assertRaisesRegex(ValueError, 'unit drift', check)
        config += b'changed'
        self.assertRaisesRegex(ValueError, 'unit drift', check, integrated=True)
        self.command.side_effect = command
        self.assertRaisesRegex(ValueError, 'unit drift', check, integrated=True)
        with self.assertRaisesRegex(ValueError, 'different recovery pair'):
            self.check(pin)
        read.reset_mock()
        self.assertEqual(result, check(expected=pin))
        read.assert_not_called()
        self.assertTrue(check(expected=pin, check_restored=True)['stoppedRestoredFilesMatched'])
        read.side_effect = [state, dict(pid=0, generation='other')]
        with self.assertRaisesRegex(ValueError, 'ordinary unit changed'):
            check()
        (self.seat/'unit.conf').write_text('different')
        with self.assertRaisesRegex(ValueError, 'wrong ordinary unit'):
            check()

    def test_offline_recheck_never_reads_live_service(self):
        result = self.check()
        self.assertFalse(result['restored'] or result['deploymentAuthorized'])
        self.stopped.side_effect = AssertionError
        self.command.side_effect = AssertionError
        self.ledger.unlink()
        self.assertEqual(self.check(result['pairSha256']), result)

    def test_reject_mixed_stop_or_other_service(self):
        for name, data in [('boot-sha256', '2'*64), ('stopped-since', '2'), ('seat-overlay-verified', pair.launch.RELAY),
                           ('ledger-state', 'absent'), ('launcher', 'different')]:
            path = self.seat/name
            original = path.read_bytes()
            path.write_text(data+'\n')
            with self.subTest(field=name), self.assertRaises(ValueError):
                self.check()
            path.write_bytes(original)

    def test_reject_runtime_drift(self):
        self.ledger.write_bytes(b'other')
        with self.assertRaisesRegex(ValueError, 'ledger drift'):
            self.check()
        self.command.side_effect = [b'fixture\n', b'new file']
        with self.assertRaisesRegex(ValueError, 'seat drift'):
            self.check()

    def test_detect_edited_backup_and_shared_inode(self):
        pin = self.check()['pairSha256']
        for path in (self.db/'datadir/meta/CURRENT', self.seat/'network/state', self.seat/'host-ledger/host-ledger-v1'):
            original = path.read_bytes()
            path.write_bytes(b'changed')
            with self.subTest(file=path.name), self.assertRaises(ValueError):
                self.check(pin)
            path.write_bytes(original)
        current = self.db/'datadir/meta/CURRENT'
        (self.fixture.tmp/'alias').hardlink_to(current)
        with self.assertRaisesRegex(ValueError, 'shared DB inode'):
            self.check(pin)

    def test_restored_files_require_original_pin_and_match_separate_stop(self):
        def verify(pin):
            return pair.verify(self.unit, self.db, self.seat, self.pin, expected=pin, check_restored=True)
        with self.assertRaisesRegex(ValueError, 'independent pair'):
            verify(None)
        pin = self.check()['pairSha256']
        self.stopped.return_value = dict(bootSha256='f'*64, InactiveEnterTimestampMonotonic='27')
        with self.assertRaisesRegex(ValueError, 'left original stop'):
            self.check()
        result = verify(pin)
        self.assertTrue(result['stoppedRestoredFilesMatched'])
        self.assertFalse(result['restored'] or result['deploymentAuthorized'])
        (pair.cold.DB/'meta/CURRENT').write_bytes(b'wrong DB')
        with self.assertRaisesRegex(ValueError, 'stopped DB file changed'):
            verify(pin)
