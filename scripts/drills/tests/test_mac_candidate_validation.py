import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from mac_candidate_validation import suite_result


class VerdictTests(unittest.TestCase):
    def test_suite_verdict_belongs_to_run_count(self):
        summary = "Ran 2 tests in 0.001s\n\n"
        self.assertEqual(suite_result(summary + "OK\n", 0), (2, 0, True))
        self.assertEqual(suite_result("OK\n" + summary + "OK (skipped=1)\n", 0), (2, 1, False))
        self.assertEqual(suite_result("OK\n" + summary + "FAILED (errors=1)\n", 1), (2, 0, False))
        self.assertFalse(suite_result(summary + "OK (expected failures=1)\n", 0)[2])
        self.assertFalse(suite_result(summary + "OK\n" + summary + "OK\n", 0)[2])
        self.assertFalse(suite_result("OK\n", 0)[2])
