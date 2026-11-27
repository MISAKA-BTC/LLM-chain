import hashlib
import tempfile
import unittest
from pathlib import Path

from check_decoder_candidate import pinned_file_storage

from check_decoder_soak import boundary_usage


def usage(*counts):
    rows = [{"elapsed_ms": index, "metal_allocated_bytes": None,
             "process_memory": {"storage_read_bytes": value}} for index, value in enumerate(counts)]
    return boundary_usage(rows)


class DecoderStorageUsage(unittest.TestCase):
    def test_pinned_storage_checks_the_measured_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "artifact"
            with path.open("wb") as stream:
                stream.seek(1048575)
                stream.write(b"z")
            expected = hashlib.sha256(path.read_bytes()).hexdigest()
            stat = path.stat()
            self.assertEqual(pinned_file_storage(path, expected), {
                "logical_bytes": 1048576,
                "allocated_bytes": stat.st_blocks * 512 if hasattr(stat, "st_blocks") else None,
            })
            with path.open("r+b") as stream:
                stream.write(b"x")
            with self.assertRaisesRegex(ValueError, "candidate input changed"):
                pinned_file_storage(path, expected)

    def test_interval_uses_both_worker_boundaries(self):
        observed = usage(200, None, 234)
        self.assertEqual(observed["storage_read_bytes"]["interval_bytes"], 34)
        self.assertEqual(observed["storage_read_bytes"]["available_samples"], 2)
        self.assertIsNone(observed["storage_write_bytes"]["interval_bytes"])
        self.assertIsNone(usage(None, 234)["storage_read_bytes"]["interval_bytes"])
        self.assertEqual(usage(234, 234)["storage_read_bytes"]["interval_bytes"], 0)

    def test_rejects_regression_and_malformed_observations(self):
        for values in ((500, None, 250), (0, False), (0, -1)):
            with self.subTest(values=values), self.assertRaises(ValueError):
                usage(*values)

    def test_helper_samples_have_their_own_interval_and_residency(self):
        rows = [{"elapsed_ms": index, "metal_allocated_bytes": None,
                 "process_memory": {"storage_read_bytes": index},
                 "projection_process_memory": sample}
                for index, sample in enumerate(({"resident_bytes": 42, "storage_read_bytes": 100},
                                                None, {"resident_bytes": 39, "storage_read_bytes": 130}))]
        seen = boundary_usage(rows)
        self.assertEqual(seen["storage_read_bytes"]["interval_bytes"], 2)
        self.assertEqual(seen["projection_process_memory"]["resident_bytes"]["sampled_max"], 42)
        self.assertEqual(seen["projection_process_memory"]["storage_read_bytes"]["interval_bytes"], 30)
        rows[0]["projection_process_memory"] = None
        self.assertIsNone(boundary_usage(rows)["projection_process_memory"]["storage_read_bytes"]["interval_bytes"])
