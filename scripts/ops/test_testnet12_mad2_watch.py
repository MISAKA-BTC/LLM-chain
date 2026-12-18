import json
import unittest
from hashlib import sha256

from testnet12_mad2_watch import IDENTITY, snapshot


class LocalSeat(unittest.TestCase):
    def setUp(self):
        self.tip = "a1"*64
        self.generation = 2
        self.authority = dict(rosterMarker="c1"*64, policy="d1"*64, version=1, block="e1"*64)
        self.config = dict(slot=2, peer=sha256(b"peer").hexdigest(), models=[f"{i:0128x}" for i in range(1, 8)],
                           **IDENTITY, **self.authority)
        self.proposal = dict(anchor="ef"*64, deadlineExclusive=105, generation=1, state="VOTING")
        self.move = False

    def call(self, method, args=None):
        if method == "getInfo":
            return dict(isSynced=True, p2pId="peer")
        if method == "getBlockDagInfo":
            return dict(sink=self.tip, network="testnet-12", virtualDaaScore=101)
        if method == "getPalwNodeStatus":
            return dict(genesisHash=IDENTITY["genesis"], consensusParamsId=IDENTITY["params"],
                        consensusScheduleId=IDENTITY["schedule"], importSessionAvailable=True,
                        pruningImportStable=True, importSessionPhase="idle", importSessionEpoch=self.generation)
        if method == "getBlock":
            return dict(block=dict(header=dict(hash=self.tip, daaScore=100), verboseData=dict(isChainBlock=True)))
        self.assertEqual(method, "getPalwFenceSchedule")
        self.assertEqual(args["view"], "mad2-admission")
        if self.move:
            self.generation += 1
        model = dict(model=args["key"], miningAuthorized=False, latestProposal=self.proposal)
        data = dict(kind="palwMad2Admission", selectedBlock=self.tip, selectedDaa=100, nowDaa=101,
                    authorityEnrolled=self.authority is not None, authority=self.authority, model=model)
        return dict(available=True, found=True, nowDaa=101, viewJson=json.dumps(data))

    def test_unenrolled(self):
        self.authority = self.proposal = None
        report = snapshot(self, self.config)
        self.assertIsNone(report["authority"])
        self.assertEqual(len(report["models"]), 7)

    def test_only_observed_proposal_fields(self):
        vote = snapshot(self, self.config)["models"][self.config["models"][0]]["voting"]
        self.assertEqual(vote, dict(anchor="ef"*64, generation=1, deadlineExclusive=105))

    def test_deadline_is_exclusive(self):
        self.proposal["deadlineExclusive"] = 101
        self.assertRaises(ValueError, snapshot, self, self.config)

    def test_wrong_committee(self):
        self.authority["rosterMarker"] = "ca"*64
        self.assertRaises(ValueError, snapshot, self, self.config)

    def test_stale_peer(self):
        self.config["peer"] = "f0"*32
        self.assertRaises(ValueError, snapshot, self, self.config)

    def test_generation_moved(self):
        self.move = True
        self.assertRaises(ValueError, snapshot, self, self.config)
