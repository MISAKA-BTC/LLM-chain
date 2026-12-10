import copy
import unittest

from owner0_reopen_lineage import verify_checkpoint, verify_reopened_config


class ReopenLineage(unittest.TestCase):
    def setUp(self):
        self.old_ref = {"path": "original", "sha256": "aaa"}
        self.runtime_ref = {"path": "predecessor-proof", "sha256": "bbb"}
        self.old = dict(runtimeContext=self.runtime_ref, previousContext=None, operatorKey="miner",
                        maximumAttempts=1, fundingPlan="funded-plan")
        self.new = dict(self.old, runtimeContext="reopened-runtime", previousContext=self.old_ref)
        self.runtime = dict(schema="same-claim-current-runtime-context-v1", contextKind="same-profile-reopen",
                            authorizedAdditions={}, authorizedReplacements=[], predecessorContext=self.runtime_ref)
        self.funding = dict(context=self.old_ref, submitted=dict(context=self.old_ref),
                            source=dict(block="selected", blue=5698, daa=2848, utxoCommitment="root"))
        self.before = dict(checkpoint=self.funding["source"], clockSha256="frozen", origin="same",
                           nodes=[dict(pendingTransactions=[], isSynced=False) for _ in range(4)])
        self.after = copy.deepcopy(self.before)
        for peer in self.after["nodes"]:
            peer["isSynced"] = True
        self.op = dict(helper="pinned-verifier", operation="reopen")

    def check(self):
        verify_reopened_config(self.old, self.new, self.runtime, self.funding, self.old_ref)
        verify_checkpoint(self.op, self.before, self.after, self.funding, "pinned-verifier")

    def test_one_reopen(self):
        self.check()

    def test_retired_producer_uses_distinct_verified_operation(self):
        runtime = dict(self.runtime, schema="same-claim-retired-source-runtime-context-v1",
                       contextKind="retired-source-producer-disabled")
        verify_reopened_config(self.old, self.new, runtime, self.funding, self.old_ref, retired=True)
        with self.assertRaises(ValueError):
            verify_reopened_config(self.old, self.new, runtime, self.funding, self.old_ref)
        with self.assertRaises(ValueError):
            verify_checkpoint(self.op, self.before, self.after, self.funding, "pinned-verifier",
                              operation_kind="retired-source-producer-disabled")

    def test_no_permissive_config_merge(self):
        for key, value in (("extra", "meaning"), ("operatorKey", "other"),
                           ("maximumAttempts", True), ("previousContext", None),
                           ("runtimeContext", self.runtime_ref), ("fundingPlan", "other")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                verify_reopened_config(self.old, dict(self.new, **{key: value}), self.runtime, self.funding, self.old_ref)

    def test_original_funding_keeps_both_context_bindings(self):
        for funding in (dict(self.funding, context=None), dict(self.funding, submitted={"context": self.new})):
            with self.assertRaises(ValueError):
                verify_reopened_config(self.old, self.new, self.runtime, funding, self.old_ref)

    def test_reject_changed_authority_and_other_transitions(self):
        for field, value in (("contextKind", "fee-only"), ("contextKind", "capacity"),
                             ("predecessorContext", self.old_ref), ("authorizedAdditions", {"new": "key"}),
                             ("authorizedReplacements", ["fee"])):
            with self.subTest(field=field), self.assertRaises(ValueError):
                verify_reopened_config(self.old, self.new, dict(self.runtime, **{field: value}), self.funding, self.old_ref)

    def test_keep_original_root_and_clock(self):
        for key, value in (("checkpoint", dict(self.after["checkpoint"], utxoCommitment="changed")),
                           ("clockSha256", "drift"), ("origin", "changed"), ("nodes", self.after["nodes"][:3])):
            with self.subTest(key=key), self.assertRaises(ValueError):
                verify_checkpoint(self.op, self.before, dict(self.after, **{key: value}), self.funding, "pinned-verifier")

    def test_partial_sync_or_pending_rejected(self):
        for field, value in (("isSynced", False), ("isSynced", 1), ("pendingTransactions", ["pending"])):
            after = copy.deepcopy(self.after)
            after["nodes"][2][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                verify_checkpoint(self.op, self.before, after, self.funding, "pinned-verifier")


if __name__ == "__main__":
    unittest.main()
