"""Offline checks for the initial TB1 signing seat layout. No signing or network."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import mac_paid_devnet_genesis as genesis


class PredecessorCustody(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)
        self.keys = [self.home / f"node-{i}" / "keys" for i in range(1, 5)]
        for root in self.keys:
            root.mkdir(mode=0o700, parents=True)
        self.mock = patch.object(genesis, "public_key", side_effect=lambda path, _: path)
        self.public_key = self.mock.start()
        self.addCleanup(self.mock.stop)

    def fresh(self):
        return genesis.predecessor_keys(self.keys, "openssl", fresh=True)

    def test_fresh_signer_layout_and_no_second_set(self):
        seats = self.fresh()
        self.assertEqual(seats, [d / "tb1-predecessor/signing.seed" for d in self.keys])
        for path in seats:
            self.assertEqual(path.parent.stat().st_mode & 0o777, 0o700)
        record = seats[1].parent / "retained-intent"
        record.write_bytes(b"unchanged")
        for fresh in (True, False):
            with self.assertRaises(ValueError):
                genesis.predecessor_keys(self.keys, "openssl", fresh=fresh)
        self.assertEqual(record.read_bytes(), b"unchanged")
        self.assertEqual(self.public_key.call_count, 4)

    def test_previous_layout_retained_and_refused_by_fresh(self):
        previous = [d / "predecessor.seed" for d in self.keys]
        previous[-1].touch()
        with self.assertRaises(ValueError):
            self.fresh()
        self.public_key.assert_not_called()
        self.assertFalse(any((root / "tb1-predecessor").exists() for root in self.keys))
        self.assertEqual(genesis.predecessor_keys(self.keys, "openssl", fresh=False), previous)

    def test_symlink_and_duplicate_directory(self):
        saved = self.keys[-1]
        self.keys[-1] = self.keys[0]
        with self.assertRaises(ValueError):
            self.fresh()
        self.keys[-1] = saved
        saved.rmdir()
        saved.symlink_to(self.keys[0])
        with self.assertRaises(ValueError):
            self.fresh()
        self.public_key.assert_not_called()

    def test_existing_genesis_refused_before_key_generation(self):
        (self.home / "genesis-salt").write_text("00"*32)
        (self.home / "paid-genesis-v2.borsh").touch()
        with patch.object(genesis, "check_genesis_openssl"), self.assertRaisesRegex(ValueError, "fresh"):
            genesis.prepare(self.home, fresh_tb1=True)
        self.public_key.assert_not_called()
