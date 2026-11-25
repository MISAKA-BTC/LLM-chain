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
