"""Combined isolated genesis preserves the rolling court terms and binds both input pins."""
import hashlib
from pathlib import Path
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from mac_paid_devnet_genesis import prepare_gc2_rolling_court, public_key


def pin(data):
    return hashlib.sha256(data).hexdigest()


class CombinedGenesisTest(unittest.TestCase):
    def test_incompatible_pinned_openssl_never_creates_a_seed_or_silently_falls_back(self):
        with tempfile.TemporaryDirectory() as directory:
            seed = Path(directory) / "predecessor.seed"
            with patch.dict("os.environ", OPENSSL=str(Path(directory) / "missing")):
                with self.assertRaisesRegex(ValueError, "ML-DSA-87"):
                    public_key(seed)
            self.assertFalse(seed.exists())

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.state = Path(temp.name)
        self.v7 = self.state / "v7"
        raw = bytearray(85812 + 14002 + 565)
        struct.pack_into("<8sIQQ", raw, 0, b"MSKPDV07", 1, 16, 40)
        self.v7.write_bytes(raw)
        self.source_pin = pin(raw)
        self.dealer = self.state / "dealer"
        self.set_terms(16, 48, 3, 4, bytes([1]) * 64)
        self.result = self.state / "paid-genesis-gc2-rolling-court.borsh"

    def set_terms(self, start, until, slots, trials, policy):
        self.dealer.write_bytes(struct.pack("<QQHI64s", start, until, slots, trials, policy))

    def generate(self):
        return prepare_gc2_rolling_court(self.state, self.v7, self.source_pin, self.dealer, pin(self.dealer.read_bytes()))

    def test_equal_allocation_is_bound_across_calendar_derivation(self):
        self.v7.write_bytes(b"MSKPDW07" + self.v7.read_bytes()[8:])
        with self.assertRaises(ValueError):
            self.generate()
        self.source_pin = pin(self.v7.read_bytes())
        self.generate()
        self.assertEqual(self.result.read_bytes()[:8], b"MSKPDW08")

    def test_layout_and_repeated_derivation(self):
        digest = self.generate()
        raw = self.result.read_bytes()
        source = self.v7.read_bytes()
        self.assertEqual(raw[:8], b"MSKPDV08")
        self.assertEqual(raw[8:60], source[8:60])
        self.assertNotEqual(raw[60:124], source[60:124])
        self.assertEqual(raw[124:len(source)], source[124:])
        self.assertEqual(raw[len(source):], self.dealer.read_bytes())
        self.assertEqual(digest, pin(raw))
        self.assertEqual(self.generate(), digest)
        self.assertEqual(pin(source), self.source_pin)
        self.set_terms(17, 48, 3, 4, bytes([1]) * 64)
        with self.assertRaisesRegex(ValueError, "retained combined manifest"):
            self.generate()
        self.assertEqual(self.result.read_bytes(), raw)

    def test_invalid_bounds_do_not_install(self):
        policy = bytes([1]) * 64
        for terms in [(15,48,3,4,policy), (48,48,3,4,policy), (16,48,0,4,policy), (16,48,5,4,policy), (16,48,3,4,bytes(64))]:
            with self.subTest(terms=terms):
                self.set_terms(*terms)
                with self.assertRaisesRegex(ValueError, "activation bounds"):
                    self.generate()
        self.assertFalse(self.result.exists())

    def test_independent_pins(self):
        for source, dealer in [(self.source_pin, "0" * 64), ("0" * 64, pin(self.dealer.read_bytes()))]:
            with self.assertRaises(ValueError):
                prepare_gc2_rolling_court(self.state, self.v7, source, self.dealer, dealer)
        self.assertFalse(self.result.exists())
