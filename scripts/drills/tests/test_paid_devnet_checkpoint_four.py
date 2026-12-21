"""Synthetic four-node checkpoint and wallet reads. No keys or processes."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import paid_devnet_checkpoint_four as probe


class Reopen(unittest.TestCase):
    def setUp(self):
        self.rows = [dict(outpoint=dict(transactionId="premine", index=i), utxoEntry=dict(amount=5))
                     for i in [*range(8), 40]]
        self.peers = [Mock() for _ in range(4)]
        for p in self.peers:
            p.call.return_value = dict(entries=deepcopy(self.rows))
        self.manifest = dict(genesis="genesis", premineTxid="premine", utxoCommitment="money",
                             consensusParamsId="params", consensusScheduleId="schedule")
        self.point = dict(parent="genesis", genesis="genesis", params="params", schedule="schedule",
                          parentStateRoot="root", utxoCommitment="money")
        self.report = dict(checkpoint=self.point, nodes=[dict(peer=i, sink="block") for i in range(4)])
        self.image = dict(parent="genesis", root="root", sha256="a"*64)

    def read(self, last=None, receipt=None):
        images = [self.image]*3+[receipt or self.image]
        with patch.object(probe, "observe", side_effect=[self.report, last or self.report]), \
             patch.object(probe, "pinned_carriage", side_effect=images):
            return probe.checkpoint(self.peers, "block", self.manifest, "address")

    def test_stable_across_reopen_and_utxo_order(self):
        before = self.read()
        self.peers[0].call.return_value["entries"].reverse()
        self.report["nodes"][2]["peer"] = "reopened"
        after = self.read()
        probe.check_reopen(before, after)
        self.assertEqual(after["money"]["sompi"], 45)
        for field in ("money", "checkpoint", "carriage"):
            with self.assertRaises(ValueError):
                probe.check_reopen(before, dict(after, **{field: {}}))

    def test_wrong_generation_or_branch_or_carriage(self):
        last = deepcopy(self.report)
        last["nodes"][0]["sink"] = "other"
        with self.assertRaises(ValueError):
            self.read(last=last)
        for key in ("root", "parent", "sha256"):
            with self.assertRaises(ValueError):
                self.read(receipt=dict(self.image, **{key: "other"}))
        with self.assertRaises(ValueError):
            probe.checkpoint(self.peers, "genesis", self.manifest, "address")

    def test_changed_money_and_duplicate_and_wrong_chain(self):
        peer = self.peers[-1]
        for path, key, value in [("outpoint", "index", 0), ("outpoint", "transactionId", "other"),
                                  ("utxoEntry", "amount", 4), ("utxoEntry", "amount", True)]:
            peer.call.return_value["entries"] = deepcopy(self.rows)
            peer.call.return_value["entries"][-1][path][key] = value
            with self.assertRaises(ValueError):
                self.read()


class FalconProbe(unittest.TestCase):
    def test_wallet_binds_profile_and_parent(self):
        trial = dict(activationDaa=41, registerFrom=42, spendFrom=48, generation=4, suite=42,
                     recoveryGeneration=1, recoverySeats=4, slhVerifyGas=500_000, publicDeployment=False)
        point = dict(genesis="g", params="p", schedule="s", parent="a", block="b",
                     parentDaa=0, parentStateRoot="r", palwCommitment="c")
        row = dict(trial, phase="before-pq", genesis="g", paramsId="p", scheduleId="s", selectedParent="a",
                   committedBy="b", parentDaa=0, root="r", committedRoot="c")
        def check(rows):
            probe.check_falcon(dict(falconTrial=trial), point, rows)
        check([row]*4)
        for change in (dict(spendFrom=49), dict(selectedParent="b"), dict(committedRoot="r"),
                       dict(phase="spending"), dict(paramsId="other")):
            with self.assertRaises(ValueError):
                check([dict(row, **change)]*4)
        with self.assertRaises(ValueError):
            check([row]*3+[dict(row, root="other")])

        for change in (dict(parentDaa=False), dict(recoveryGeneration=True), dict(generation=4.0),
                       dict(slhVerifyGas=499_999)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                check([row]*3+[dict(row, **change)])
        # Four matching wallets cannot legitimize an invalid manifest.
        for change in (dict(suite=0), dict(suite=2**32), dict(spendFrom=42), dict(spendFrom=2**64-1),
                       dict(registerFrom=40), dict(recoverySeats=5), dict(publicDeployment=True),
                       dict(slhVerifyGas=0), dict(generation=-1), dict(recoveryGeneration=True)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                probe.check_falcon(dict(falconTrial=dict(trial, **change)), point, [dict(row, **change)]*4)

    def test_duplicate_trial_terms_are_not_rewritten(self):
        with self.assertRaisesRegex(ValueError, "duplicate Falcon setting"):
            probe.falcon_terms(b'{"suite":0,"suite":42}')
        self.assertEqual(probe.falcon_terms(b'{"suite":42}'), {"suite": 42})
