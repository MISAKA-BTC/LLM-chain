import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from mac_candidate_validation import suite_result, worker_timing_summary


class VerdictTests(unittest.TestCase):
    def test_suite_verdict_belongs_to_run_count(self):
        summary = "Ran 2 tests in 0.001s\n\n"
        self.assertEqual(suite_result(summary + "OK\n", 0), (2, 0, True))
        self.assertEqual(suite_result("OK\n" + summary + "OK (skipped=1)\n", 0), (2, 1, False))
        self.assertEqual(suite_result("OK\n" + summary + "FAILED (errors=1)\n", 1), (2, 0, False))
        self.assertFalse(suite_result(summary + "OK (expected failures=1)\n", 0)[2])
        self.assertFalse(suite_result(summary + "OK\n" + summary + "OK\n", 0)[2])
        self.assertFalse(suite_result("OK\n", 0)[2])

    def test_run_needs_job_and_inference_from_one_complete_attempt(self):
        job = dict(node_id="node-1", session_id="s", attempt_id="a", phase="job_worker",
                   status="MEASURED_LOCAL_ATTEMPT", outcome="ok")
        inference = dict(job, phase="inference")

        def summary(rows, issues=()):
            return worker_timing_summary(dict(local_attempt_durations=rows, issues=issues))

        self.assertTrue(summary([job, inference])["localTimingComplete"])
        for rows in ([], [job], [job, dict(inference, attempt_id="b")],
                     [job, dict(inference, session_id="t")], [job, dict(inference, node_id="node-2")],
                     [job, dict(inference, outcome="error")], [job, dict(inference, identity_complete=False)],
                     [job, dict(inference, status="UNDETERMINED")]):
            self.assertFalse(summary(rows)["localTimingComplete"])
        self.assertFalse(summary([job, inference], ["SEQUENCE_GAP:s"])["localTimingComplete"])
