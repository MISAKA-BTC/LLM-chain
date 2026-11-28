import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from decoder_report import DecoderReport, selected_report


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

    def test_selected_record_keeps_batch_offsets_and_checks_the_tail(self):
        jobs = [{"generated": [1, 2]}, {"generated": [3]}, {"generated": [4, 5, 6]}]
        with TemporaryDirectory() as directory:
            path = Path(directory) / "report.json"
            wire = json.dumps({"records": jobs, "tag": 7}, separators=(",", ":"))
            path.write_text(wire)
            lengths = []
            self.assertEqual(selected_report(path, 1, answer_lengths=lengths),
                             {"records": [None, jobs[1], None], "tag": 7})
            self.assertEqual(lengths, [2, 1, 3])
            for index in (-1, len(jobs)):
                with self.assertRaisesRegex(ValueError, "unknown record"):
                    selected_report(path, index)
            path.write_text(wire[:-1])
            with self.assertRaises(ValueError):
                selected_report(path, 0)

    def test_legacy_metadata_numbers_cross_chunk_boundaries(self):
        for number in ("-120", "12.34", "1.25e-12"):
            for offset in range(1, len(number) + 1):
                prefix, middle = '{"pad":"', '","value":'
                pad = "x" * ((64 << 10) - offset - len(prefix) - len(middle))
                wire = prefix + pad + middle + number + ', "records" : [{}]}'
                records, metadata = self.read(wire)
                self.assertEqual(records, [{}])
                self.assertEqual(metadata["value"], json.loads(number))

    def test_metadata_only_logit_program_input_and_tail(self):
        with TemporaryDirectory() as directory:
            file = Path(directory) / "report.json"
            file.write_text('  { "decoder_spec": {"x":3} }')
            self.assertEqual(DecoderReport(file).read_metadata(), {"decoder_spec": {"x": 3}})
            with self.assertRaises(ValueError):
                list(DecoderReport(file).records())
            for text in ('{ "records": [], "x":12e }', '{ "x": 2, "records":[{},] }',
                         '{ "records": [], "records":[] }', '{ "records":[] } trailing'):
                file.write_text(text)
                with self.assertRaises(ValueError):
                    DecoderReport(file).read_metadata()

    def test_duplicate_pinned_metadata_on_either_side_of_records(self):
        for field in ("decoder_spec", "readout", "trace_opening", "trace_openings"):
            for first in ("null", "{}"):
                with self.subTest(field=field, first=first), self.assertRaisesRegex(ValueError, f"duplicate field {field}"):
                    self.read('{"' + field + '":' + first + ',"records":[{}],"' + field + '":{}}')

    def test_nested_fields_have_one_interpretation(self):
        for field, wire in (
            ("attempt", '{"records":[{"attempt":"a","attempt":"b"}]}'),
            ("ticket", '{"records":[{"work":{"ticket":"a","ticket":"b"}}]}'),
            ("root", '{"records":[{"trace_positions":[{"root":"a","root":"b"}]}]}'),
            ("slot", '{"decoder_spec":{"slot":0,"slot":1},"records":[]}'),
        ):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, f"duplicate field {field}"):
                self.read(wire)

    def test_empty_and_malformed(self):
        self.assertEqual(self.read('{"records":[]}'), ([], {}))
        for suffix in ('{},]}', '{} {}]}', '{}', '{}],}', '{}]} trailing', '{}],"records":[]}'):
            with self.subTest(suffix=suffix), self.assertRaises(ValueError):
                self.read('{"records":[' + suffix)


if __name__ == "__main__":
    unittest.main()
