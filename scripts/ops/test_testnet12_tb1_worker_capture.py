from copy import deepcopy
from hashlib import sha256
import json
from unittest import TestCase

from testnet12_tb1_worker_capture import convert


class WorkerCapture(TestCase):
    def setUp(self):
        self.review = dict(
            genesis="1"*128, claim="2"*128, originalBlock="3"*128,
            workload=dict(model="SmolLM2-1.7B", artifact_sha256="a"*64, job_input_sha256="b"*64,
                          execution_profile_sha256="c"*64, positions=98, generated_tokens=2),
        )
        self.review["readbacks"] = {
            "original": dict(carrierBlock="3"*128, observedAt="4"*128),
            "approval": dict(carrierBlock="5"*128, observedAt="6"*128),
            "final": dict(carrierBlock=None, observedAt="8"*128),
        }
        self.rows = [dict(
            schema="misaka-paid-worker-timing-v1", stage=stage,
            genesis=self.review["genesis"], claim=self.review["claim"], originalBlock=self.review["originalBlock"],
            **readback,
            elapsedNs=dict(eligibilityObserved=0, executionFinished=None if stage == "final" else 1,
                           submitted=2, selectedObserved=3),
        ) for stage, readback in self.review["readbacks"].items()]

    def bundle(self, rows):
        raw = b"".join((json.dumps(row) + "\n").encode() for row in rows)
        self.review["logs"] = {"worker.stderr": sha256(raw).hexdigest()}
        return {"worker.stderr": raw}

    def test_projects_local_intervals_and_explicit_final_readback(self):
        report = convert(self.review, self.bundle(self.rows))
        self.assertEqual(report["stages"]["final"]["selectedBlock"], "8"*128)
        self.assertEqual(report["stages"]["approval"]["monotonicNs"], dict(
            panel_observed=0, inventory_replay_finished=1, approval_submitted=2))

    def test_missing_and_duplicate_stages_fail(self):
        for rows, message in ((self.rows[:-1], "incomplete"), (self.rows + self.rows[-1:], "duplicate")):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                convert(self.review, self.bundle(rows))

    def test_mismatched_readback_and_identity_fail(self):
        cases = (("observedAt", "9"*128, "unreviewed"), ("genesis", "9"*128, "mixed"))
        for field, value, message in cases:
            rows = deepcopy(self.rows)
            rows[1][field] = value
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, message):
                convert(self.review, self.bundle(rows))

    def test_log_pin_and_incomplete_worker_clock_fail(self):
        logs = self.bundle(self.rows)
        logs["worker.stderr"] += b" "
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            convert(self.review, logs)
        rows = deepcopy(self.rows)
        rows[0]["elapsedNs"]["executionFinished"] = None
        with self.assertRaisesRegex(ValueError, "execution timestamp"):
            convert(self.review, self.bundle(rows))
