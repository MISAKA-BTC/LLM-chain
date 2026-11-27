import unittest

from check_decoder_soak import boundary_usage


def usage(*counts):
    rows = [{"elapsed_ms": index, "metal_allocated_bytes": None,
             "process_memory": {"storage_read_bytes": value}} for index, value in enumerate(counts)]
    return boundary_usage(rows)


class DecoderStorageUsage(unittest.TestCase):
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
