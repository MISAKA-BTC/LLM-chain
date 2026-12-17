"""Set T12_EPOCH_ROOT to the parent directory of epoch35, epoch25 and exec24."""
from copy import deepcopy
import os
from pathlib import Path
import unittest

from testnet12_epoch35 import admission, chain, load, reconcile, services, verify_state


@unittest.skipUnless(os.getenv("T12_EPOCH_ROOT"), "requires public epoch evidence")
class Epoch35(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = load(Path(os.environ["T12_EPOCH_ROOT"]))
        cls.peer = cls.data["pre"]["a"]
        cls.tip = cls.peer["head"][0]

    def test_four_peers_and_child_state(self):
        report = reconcile(**self.data)
        self.assertEqual((report["selectedBlocks"], report["acceptedIds"]), (1425, 1753))
        self.assertEqual(report["accruedSompi"], 456_120_626_364_000)
        self.assertEqual((report["fundedCandidates"], report["classes"]), (24, 7))
        self.assertTrue(report["baseAttemptHasBlockRoom"])
        self.assertFalse(report["authorityEnrolled"])
        self.assertEqual((report["allocatedModels"], report["miningAuthorized"]), (0, 0))
        self.assertFalse(report["committeeAppointmentVerified"])

    def test_reject_repeated_acceptance_and_wrong_last_page(self):
        before = deepcopy(self.data["before"])
        records = before["acceptedTransactionIds"]
        records[1]["acceptedTransactionIds"] = records[0]["acceptedTransactionIds"]
        with self.assertRaisesRegex(ValueError, "repeated"):
            chain(before, self.data["pages"], self.data["edge"], self.tip)
        pages = deepcopy(self.data["pages"])
        pages["d"]["pages"][-1][1] -= 1
        with self.assertRaisesRegex(ValueError, "page end"):
            chain(self.data["before"], pages, self.data["edge"], self.tip)

    def test_parent_budget_and_classes_are_bound_to_child(self):
        child = self.data["verified"]["child"]
        for count in (1424, 1426):
            with self.assertRaisesRegex(ValueError, "budget"):
                verify_state(self.data["proof"], self.peer["head"], child, self.data["prefix"], count)
        proof = deepcopy(self.data["proof"])
        proof[0]["rows"][0]["value"][0] ^= 1
        with self.assertRaisesRegex(ValueError, "inventory"):
            verify_state(proof, self.peer["head"], child, self.data["prefix"], 1425)

    def test_block_capacity_does_not_grant_authority_or_mining(self):
        classes = self.data["verified"]["classes"]
        base = self.peer["alloc"]["data"]["baseAttemptBudgetModel"]
        for mutation in [
            lambda p: p["alloc"]["data"].update(baseAttemptBudgetModel=next(m for m in classes if m != base)),
            lambda p: p["alloc"]["data"].update(modelCount=1),
            lambda p: p["alloc"]["data"].update(baseAttemptHasBlockRoom=False),
            lambda p: p["admission"][base]["data"]["model"].update(miningAuthorized=True),
            lambda p: p["governance"]["data"].update(authorityEnrolled=True),
            lambda p: p["admission"].pop(base),
            lambda p: p["admission"][base].update(nowDaa=30632),
        ]:
            with self.subTest(line=mutation.__code__.co_firstlineno):
                peer = deepcopy(self.peer)
                mutation(peer)
                with self.assertRaises(ValueError):
                    admission(peer, self.tip, 30632, classes, 1425)

    def test_pool_needs_distinct_funded_seats_and_matching_plan(self):
        for mutation in [
            lambda p: p["funds"]["outpoints"][0].update(amount=20_165_333_012),
            lambda p: p["funds"]["outpoints"][0].update(present=False),
            lambda p: p["funds"]["outpoints"].pop(),
            lambda p: p["checkPool"]["data"]["seats"][0].update(operator=p["checkPool"]["data"]["seats"][1]["operator"]),
            lambda p: p["profile"].update(admission_plan=""),
            lambda p: p["committee"].update(nowDaa=30633),
            lambda p: p["leasePage"].update(more=True),
        ]:
            with self.subTest(line=mutation.__code__.co_firstlineno):
                peer = deepcopy(self.peer)
                mutation(peer)
                with self.assertRaises(ValueError):
                    services(peer, self.tip, 30632)
