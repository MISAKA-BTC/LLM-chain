"""Set T12_EPOCH_ROOT to the evidence parent."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

import testnet12_parent46 as audit


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "external parent46 observations required")
class Parent46(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.clock, cls.data = audit.load(Path(os.environ["T12_EPOCH_ROOT"]))

    def changed(self, name):
        return {**self.data, name: deepcopy(self.data[name])}

    def test_same_submissions_and_different_parent_branches(self):
        report = audit.verify(self.clock, self.data)
        self.assertEqual((report["parents"], report["selected_parents"]), (14, 13))
        self.assertEqual((report["old_parent_submissions"], report["selected_parent_submissions"]), (2, 19))
        self.assertEqual(report["submissions_already_in_clock45"], 21)
        self.assertEqual(report["distinct_job_anchors"], 21)
        self.assertEqual(report["tickets_within_reported_target"], 21)
        self.assertEqual(report["parent_headers_missing_admission_records"], 14)
        self.assertFalse(report["worker_invocations_matched"])
        self.assertFalse(report["authorization_at_inference_start_verified"])

    def test_old_parent_cannot_be_relabelled_or_dropped(self):
        data = self.changed("result.json")
        data["result.json"]["parents"][audit.OLD]["onChain"] = True
        with self.assertRaisesRegex(ValueError, "parent selection"):
            audit.verify(self.clock, data)
        data = self.changed("fleet.json")
        data["fleet.json"]["d"]["rows"].pop()
        with self.assertRaisesRegex(ValueError, "parent observation"):
            audit.verify(self.clock, data)

    def test_other_jobs_claim_and_ticket_rejected(self):
        for field in ("claim", "ticket", "parent", "bond", "model"):
            with self.subTest(field=field):
                data = self.changed("result.json")
                attempts = data["result.json"]["attempts"]
                attempts[0][field] = next(r[field] for r in attempts if r[field] != attempts[0][field])
                with self.assertRaisesRegex(ValueError, "job linkage|wrong ticket"):
                    audit.verify(self.clock, data)

    def test_aux_key_and_inventory_substitutions(self):
        name = audit.OLD + ".gz"
        data = self.changed(name)
        data[name]["rows"][-1]["value"][0] ^= 1
        with self.assertRaisesRegex(ValueError, "aux opening"):
            audit.verify(self.clock, data)
        name = self.data["result.json"]["refs"][0]
        data = self.changed(name)
        data[name]["proof"]["rows"][0]["value"][0] ^= 1
        with self.assertRaisesRegex(ValueError, "class root"):
            audit.verify(self.clock, data)

    def test_nonce_in_same_bucket_changes_challenge_but_not_ticket(self):
        h = deepcopy(self.clock["headers.gz"][0])
        original = audit.job_ticket(h)
        h["nonce"] += 1
        with self.assertRaisesRegex(ValueError, "challenge"):
            audit.job_ticket(h)
        raw = bytes(h["palwCommitment"])
        position = raw[6:70] + audit.keyed(b"BlockPrePowHash64", audit.header_bytes(h, True))
        challenge = audit.keyed(b"misaka-palw/attempt-v2/challenge/v1", position +
                                h["timestamp"].to_bytes(8, "little") + h["nonce"].to_bytes(8, "little") + raw[134:266])
        h["palwCommitment"][70:134] = challenge
        self.assertEqual(audit.job_ticket(h), original)


if __name__ == "__main__":
    unittest.main()
