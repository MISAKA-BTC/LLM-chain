"""Offline regression for the unsigned W15 catalog builder."""
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import w15_genesis_catalog as catalog


class Opening(unittest.TestCase):
    def setUp(self):
        evidence = Path(__file__).resolve().parents[3] / "docs/evidence/palw"
        candidate = json.loads((evidence / "testnet12-smollm2-1.7b-hex64-candidate.json").read_bytes())
        self.binding = (evidence / "testnet12-smollm2-initial-binding.borsh").read_bytes()
        self.decoder = dict(inventory_root=candidate["inventoryRoot"], tokenizer_id=candidate["tokenizerId"],
                            digest=candidate["descriptor"], canonical_hex=candidate["frameHex"],
                            hex64_program_disclosure_hex=candidate["programDisclosureHex"])

    def test_matches_first_native_opening_byte_for_byte(self):
        pair = catalog.base.smollm2_opening()
        catalog.base.check_smollm2_opening(pair)
        self.assertEqual(catalog.opening(self.decoder, self.binding),
                         catalog.models._first() + catalog.models._field(pair))

    def test_changed_decoder_and_class_fail(self):
        for field, value in self.decoder.items():
            with self.subTest(field=field), self.assertRaises(ValueError):
                catalog.opening({**self.decoder, field: value[:-1] + ('0' if value[-1] != '0' else '1')}, self.binding)
        for offset in (0, 2, 202):
            changed = bytearray(self.binding)
            changed[offset] ^= 1
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                catalog.opening(self.decoder, bytes(changed))

    def test_source_roster_is_checked_before_writing(self):
        rows = [{"sourceModel": model} for model in catalog.models._sources()]
        with TemporaryDirectory() as root:
            path = Path(root) / "openings"
            for bad in (rows, rows[:3], rows[:3] + rows[:1], rows[1:]):
                with self.assertRaises(ValueError):
                    catalog.assemble(bad, path)
            self.assertFalse(path.exists())


if __name__ == "__main__":
    unittest.main()
