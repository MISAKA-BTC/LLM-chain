import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from decoder_report import DecoderReport


class DecoderReportTests(unittest.TestCase):
    def read(self, text):
        with TemporaryDirectory() as directory:
            path = Path(directory) / "report.json"
            path.write_text(text, encoding="utf-8")
            reader = DecoderReport(path)
            records = list(reader.records())
            return records, reader.metadata

    def test_multiple_chunks_and_external_layout(self):
        records = [{"payload": '"]},é漢' * 40000}, {"generated": [2]}]
        metadata = {"decoder_spec": {"digest": "abc"}}
        for doc, indent in [({"records": records, **metadata}, None), ({**metadata, "records": records}, 2)]:
            wire = json.dumps(doc, ensure_ascii=False, separators=(",", ":"), indent=indent)
            self.assertEqual(self.read(wire), (records, metadata))

    def test_separator_at_chunk_edge(self):
        for adjustment in range(-2, 3):
            records = [{"x": "a" * ((64 << 10) - 8 + adjustment)}, {}]
            wire = json.dumps({"records": records}, separators=(",", ":"))
            self.assertEqual(self.read(wire), (records, {}))

    def test_empty_and_malformed(self):
        self.assertEqual(self.read('{"records":[]}'), ([], {}))
        for suffix in ('{},]}', '{} {}]}', '{}', '{}],}', '{}]} trailing', '{}],"records":[]}'):
            with self.subTest(suffix=suffix), self.assertRaises(ValueError):
                self.read('{"records":[' + suffix)


if __name__ == "__main__":
    unittest.main()
