"""Test the same retained files under both directory and individual guards."""
from pathlib import Path
import os
from tempfile import TemporaryDirectory
from unittest import TestCase, mock
from testnet12_tb1_edge_worker import paid_observer as observer


class RetainedFiles(TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()
        self.pins = observer.Pins()
        for n in range(12):
            path = self.root / str(n // 4) / str(n)
            path.parent.mkdir(exist_ok=True)
            path.write_bytes(bytes([n]))
            self.pins.read(path)
        self.target = self.root / '2' / '10'
        self.pins.guard()

    def reject(self):
        for guard in (self.pins.guard, self.pins._individual_guard):
            with self.subTest(name=guard.__name__), self.assertRaises((ValueError, OSError, RuntimeError)):
                guard()

    def test_changed(self):
        self.target.write_bytes(b'changed')
        self.reject()

    def test_duplicate_inode_link(self):
        os.link(self.target, self.root / 'alias')
        self.reject()

    def test_deleted(self):
        self.target.unlink()
        self.reject()

    def test_identical_bytes_new_inode(self):
        new = self.root / 'new'
        new.write_bytes(self.target.read_bytes())
        new.replace(self.target)
        self.reject()

    def test_leaf_link(self):
        moved = self.target.rename(self.root / 'moved')
        self.target.symlink_to(moved)
        self.reject()

    def test_directory_link_even_with_identical_files(self):
        old = self.target.parent
        moved = old.rename(self.root / 'moved')
        old.symlink_to(moved, target_is_directory=True)
        self.reject()

    def test_new_read_included(self):
        self.pins.guard()
        new = self.root / 'added'
        new.write_bytes(b'a')
        self.pins.read(new)
        new.write_bytes(b'bb')
        self.reject()

    def test_small_set_fallback(self):
        small = observer.Pins()
        small.read(self.target)
        small.guard()
        self.target.unlink()
        with self.assertRaises((ValueError, OSError, RuntimeError)):
            small.guard()

    def test_directory_swap_during_guard(self):
        if not hasattr(os, 'O_NOFOLLOW_ANY'):
            self.skipTest('requires O_NOFOLLOW_ANY')
        old = self.target.parent
        stat = os.stat
        def replace(name, *args, **kwargs):
            row = stat(name, *args, **kwargs)
            if name == '10' and kwargs.get('dir_fd') is not None:
                old.rename(self.root / 'moved')
                old.mkdir()
            return row
        with mock.patch.object(observer.os, 'stat', side_effect=replace), self.assertRaises((OSError, ValueError, RuntimeError)):
            self.pins.guard()
