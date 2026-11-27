import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

DRILLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(DRILLS))
from copy_closed_rocksdb import copy_closed_db


@unittest.skipUnless(os.name == 'posix', 'POSIX record locks')
class ClosedDbCopyTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.source = Path(directory.name) / 'db'
        self.target = self.source.with_name('scratch')
        self.source.mkdir()
        (self.source / 'CURRENT').write_text('MANIFEST-1\n')
        (self.source / '000001.log').write_bytes(b'pending WAL data')
        self.lock = self.source / 'LOCK'

    def test_writer_excludes_copy(self):
        import fcntl
        with self.lock.open('wb') as handle:
            fcntl.lockf(handle, fcntl.LOCK_EX)
            run = subprocess.run([sys.executable, DRILLS / 'copy_closed_rocksdb.py', self.source, self.target],
                                 capture_output=True, text=True)
            self.assertNotEqual(run.returncode, 0)
            self.assertIn('BlockingIOError', run.stderr)
            self.assertFalse(self.target.exists())

    def test_reader_excludes_writer_until_copy_finishes(self):
        from palw_devnet_snapshot import copy_regular_file
        self.lock.touch()
        def copy(path, target, reserve):
            check = subprocess.run([sys.executable, '-c',
                                    'import fcntl,sys; f=open(sys.argv[1],"rb+"); fcntl.lockf(f,fcntl.LOCK_EX|fcntl.LOCK_NB)',
                                    self.lock], capture_output=True, text=True)
            self.assertIn('BlockingIOError', check.stderr)
            copy_regular_file(path, target, reserve)
        with patch('palw_devnet_snapshot.copy_regular_file', side_effect=copy):
            copy_closed_db(self.source, self.target)
        wal = self.target / '000001.log'
        self.assertEqual(wal.read_bytes(), b'pending WAL data')
        wal.write_bytes(b'recovered')
        self.assertEqual((self.source / wal.name).read_bytes(), b'pending WAL data')

    def test_unopened_checkpoint_and_first_open_during_copy(self):
        from palw_devnet_snapshot import copy_regular_file
        def first_open(path, target, reserve):
            self.lock.touch()
            copy_regular_file(path, target, reserve)
        with patch('palw_devnet_snapshot.copy_regular_file', side_effect=first_open):
            with self.assertRaisesRegex(ValueError, 'opened during'):
                copy_closed_db(self.source, self.target)
        self.assertFalse(self.target.exists())
        self.lock.unlink()
        copy_closed_db(self.source, self.target)
        self.assertFalse(self.lock.exists())
        self.assertTrue((self.target / '000001.log').is_file())

    def test_space_failure_and_existing_destination(self):
        with self.assertRaisesRegex(ValueError, 'free bytes'):
            copy_closed_db(self.source, self.target, reserve=1 << 62)
        self.assertFalse(self.target.exists())
        self.target.mkdir()
        (self.target / 'prior').touch()
        with self.assertRaises(FileExistsError):
            copy_closed_db(self.source, self.target)
        self.assertTrue((self.target / 'prior').exists())

    def test_peer_restore_preserves_retained_aliases_without_writable_links_to_source(self):
        from tb1_resume_claim import restore_peer
        peer = self.source.parent / 'peer'
        net = peer / 'misaka-testnet-12'
        for db in ('meta', 'consensus/gen-0'):
            path = net / 'datadir' / db
            path.mkdir(parents=True)
            (path / 'CURRENT').write_text('MANIFEST-1\n')
        (net / 'palw-drill-genesis').touch()
        (peer / 'rfc12-private-probe-v1.json').write_text('{}')
        retained = net / 'palw-retention'
        retained.mkdir()
        material = retained / 'claim.material'
        material.write_bytes(b'original')
        os.link(material, retained / 'claim.answer')
        # Lose headroom at the second DB after the first was already copied.
        from tb1_resume_claim import scratch_reserve
        from palw_devnet_volume import S3_FREE_FLOOR
        self.assertEqual(scratch_reserve(Path.home()), S3_FREE_FLOOR)
        expected_floor = scratch_reserve(self.target.parent)
        def lose_room(src, dst, reserve):
            self.assertEqual(reserve, expected_floor)
            if src.name == 'gen-0':
                raise ValueError('fixture volume lost headroom')
            copy_closed_db(src, dst, 0)
        with patch('tb1_resume_claim.copy_closed_db', side_effect=lose_room):
            with self.assertRaisesRegex(ValueError, 'lost headroom'):
                restore_peer(peer, self.target, indexed=False)
        self.assertFalse(self.target.exists())
        self.assertTrue((net / 'datadir/meta/CURRENT').is_file())
        # Only peer 3 has an index in the saved four-peer archive. Omitted
        # indices can be rebuilt, but a present broken index must fail.
        index = net / 'datadir/utxoindex'
        index.mkdir()
        with patch('tb1_resume_claim.scratch_reserve', return_value=0):
            with self.assertRaises(FileNotFoundError):
                restore_peer(peer, self.target)
            self.assertFalse(self.target.exists())
            index.rmdir()
            restore_peer(peer, self.target)
        restored = self.target / material.relative_to(peer)
        self.assertFalse(os.path.samefile(material, restored))
        self.assertTrue(os.path.samefile(restored, restored.with_suffix('.answer')))
        restored.write_bytes(b'only scratch')
        self.assertEqual(material.read_bytes(), b'original')
        (retained / 'outside').symlink_to(self.source)
        refused = self.target.with_name('refused')
        with self.assertRaisesRegex(ValueError, 'sealed peer'):
            restore_peer(peer, refused, indexed=False)
        self.assertFalse(refused.exists())
