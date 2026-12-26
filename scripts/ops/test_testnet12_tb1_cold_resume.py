"""Negative controls for an interrupted initial download, without launching nodes."""
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from testnet12_tb1_cold_resume import check_recovery, inventory


class Restart(TestCase):
    def test_reconnect_is_not_offline_recovery(self):
        target = dict(virtual=290, sink='b'*128)
        cut = [247, 'a'*128]
        check_recovery(cut, cut, [0, True, target, True], target)
        for mark in ([0, False, target, True], [0, True, target, False],
                     [False, True, target, True], [0, True, dict(target, sink='c'*128), True]):
            with self.assertRaises(ValueError):
                check_recovery(cut, cut, mark, target)

    def test_different_interruption_or_no_work_remaining(self):
        target = dict(virtual=290, sink='b'*128)
        cut = [247, 'a'*128]
        mark = [0, True, target, True]
        for other in ([246, cut[1]], [247, 'd'*128]):
            with self.assertRaises(ValueError):
                check_recovery(cut, other, mark, target)
        for terminal in ([290, cut[1]], [247, target['sink']], [0, cut[1]]):
            with self.assertRaises(ValueError):
                check_recovery(terminal, terminal, mark, target)

    def test_db_inventory_handles_empty_lock_and_rejects_aliases(self):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            (root/'LOCK').touch()
            (root/'data').write_bytes(b'one')
            expected = inventory(root)
            self.assertIn('LOCK', expected)
            (root/'data').write_bytes(b'two')
            self.assertNotEqual(inventory(root), expected)
            (root/'alias').symlink_to(root/'data')
            with self.assertRaises(ValueError):
                inventory(root)
