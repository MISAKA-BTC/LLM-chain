import hashlib
from pathlib import Path
import struct
import unittest

from smol_admission_carriers import CLASS, CONTAINER
from testnet12_smol_binding_rows import rows, check_change


def sized(part):
    return struct.pack("<Q", len(part))+part


class HistoricalBinding(unittest.TestCase):
    def setUp(self):
        self.opening = (Path(__file__).resolve().parents[2] /
                        "docs/evidence/palw/testnet12-smollm2-initial-binding.borsh").read_bytes()
        self.key = bytes([11])+bytes.fromhex(CLASS)
        self.row = (bytes([17])+bytes.fromhex(CONTAINER)+self.opening[132:196]
                    +struct.pack("<HQQ", 0, 1330311, 31891))
        self.first = bytes.fromhex("0000332af4")+bytes(60)
        self.before = {self.first: bytes(218)}
        self.after = {**self.before, self.key: self.row}

    def encoded(self, data):
        body = b"".join(sized(k)+sized(v) for k, v in data.items())
        digest = hashlib.blake2b(sized(b"staged_public_courts")+struct.pack("<Q", len(data))+body,
                                 key=b"misaka-palw/state-v2/collection/v1").hexdigest()
        return b"prefix\xf8"+struct.pack("<I", len(data))+b"".join(k+v for k, v in data.items()), digest

    def test_authenticated_insertion(self):
        check_change(rows(*self.encoded(self.before)), rows(*self.encoded(self.after)), self.opening, 31891)

    def test_existing_binding_cannot_count(self):
        self.assertRaises(ValueError, check_change, self.after, self.after, self.opening, 31891)

    def test_edited_adjacent_row(self):
        self.after[self.first] = b"changed"
        self.assertRaises(ValueError, check_change, self.before, self.after, self.opening, 31891)

    def test_wrong_daa_and_opening(self):
        self.assertRaises(ValueError, check_change, self.before, self.after, self.opening, 31890)
        self.assertRaises(ValueError, check_change, self.before, self.after, self.opening[:-1], 31891)

    def test_changed_and_ambiguous_frames(self):
        raw, root = self.encoded(self.after)
        for bad in (raw[:-1], raw+raw, raw[:-1]+b"x", raw.replace(b"\xf8", b"\xf7", 1)):
            self.assertRaises(ValueError, rows, bad, root)

    def test_other_root(self):
        self.assertRaises(ValueError, rows, self.encoded(self.before)[0], self.encoded(self.after)[1])
