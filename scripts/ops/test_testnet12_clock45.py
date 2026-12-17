"""Set T12_EPOCH_ROOT to the parent of clock45 and window40."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

import testnet12_clock45 as audit


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "external clock45 observations required")
class Clock45(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = audit.load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, name):
        return {**self.data, name: deepcopy(self.data[name])}

    def test_block_room_and_no_mining_authorization_coexist(self):
        report = audit.verify(self.data)
        self.assertTrue(report["base_block_room"])
        self.assertEqual(report["mining_authorized_classes"], 0)
        self.assertEqual(report["allocated_models"], 0)
        self.assertEqual((report["submissions"], report["overlapping"], report["union"]), (21, 4, 94))
        self.assertEqual(report["registered_claims_at_lookup"], 0)
        self.assertEqual(report["refusal_summaries_per_peer"], 21)
        self.assertEqual(report["classified_log_lines_per_peer"], 38)
        self.assertEqual(report["source_log_lines_per_peer"], 38)
        self.assertFalse(report["refusal_hash_join_verified"])
        self.assertEqual(report["timings"]["b"]["cache_seconds"], [])
        self.assertEqual(report["timings"]["c"]["cache_seconds"], [382.2038, 372.6977, 385.2589, 367.3583])
        self.assertIsNone(report["first_inference_intervals"])
        self.assertIsNone(report["inference_interval_limit_seconds"])
        self.assertNotIn("six_hundred_second_goal_verified", report)
        self.assertFalse(report["authorization_at_job_start_verified"])

    def test_stale_allocation_or_different_selected_hash(self):
        data = self.changed("first.json")
        data["first.json"]["b"]["alloc"] = self.data["alloc.gz"]
        with self.assertRaisesRegex(ValueError, "stable authorization"):
            audit.verify(data)
        data = self.changed("first.json")
        data["first.json"]["c"]["last"][0] = self.data["alloc.gz"]["tipBlock"]
        with self.assertRaisesRegex(ValueError, "stable authorization"):
            audit.verify(data)

    def test_wrong_room_or_permission(self):
        data = self.changed("first.json")
        data["first.json"]["a"]["alloc"]["baseAttemptHasBlockRoom"] = False
        with self.assertRaisesRegex(ValueError, "BASE room"):
            audit.verify(data)
        for class_name in ("b", "c"):
            name = self.data["summary.json"]["report"][class_name]["classId"] + "-first.gz"
            data = self.changed(name)
            data[name]["model"]["miningAuthorized"] = True
            with self.assertRaisesRegex(ValueError, "mining authorization"):
                audit.verify(data)

    def test_claim_registration_and_missing_verdict(self):
        data = self.changed("first.json")
        data["first.json"]["d"]["q"][0][3] = True
        with self.assertRaisesRegex(ValueError, "Claim"):
            audit.verify(data)
        data = self.changed("verdict.json")
        data["verdict.json"]["d"]["verdict"]["c"].pop()
        with self.assertRaisesRegex(ValueError, "missing refusal"):
            audit.verify(data)

    def test_duplicate_label_cannot_be_erased_or_charged_to_another_block(self):
        data = self.changed("verdict.json")
        rows = data["verdict.json"]["a"]["verdict"]["b"]
        rows[4][0] -= 1
        rows[3][0] += 1
        with self.assertRaisesRegex(ValueError, "wrong refusal summary"):
            audit.verify(data)

    def test_monotonic_intervals_are_not_wall_times_or_cache_intervals(self):
        data = self.changed("c.json")
        data["c.json"]["rows"][5][0] += 1_000_000
        with self.assertRaisesRegex(ValueError, "measurements"):
            audit.verify(data)
        data = self.changed("summary.json")
        data["summary.json"]["report"]["b"]["new"] = 16
        with self.assertRaisesRegex(ValueError, "producer"):
            audit.verify(data)

    def test_changed_unsigned_attempt_and_accepted_transaction(self):
        data = self.changed("headers.gz")
        data["headers.gz"][-1]["palwCommitment"][70] ^= 1
        with self.assertRaisesRegex(ValueError, "attempt ID"):
            audit.verify(data)
        data = self.changed("series.gz")
        data["series.gz"][-1]["acceptedTransactions"][0]["verboseData"]["transactionId"] = "0"*128
        with self.assertRaisesRegex(ValueError, "accepted-ID root"):
            audit.verify(data)


if __name__ == "__main__":
    unittest.main()
