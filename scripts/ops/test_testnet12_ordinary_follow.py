from copy import deepcopy
from hashlib import sha256
import json
import unittest
from unittest.mock import patch

import testnet12_ordinary_follow as follow
from test_testnet12_public_fence_preflight import snapshot


def block(i):
    return format(i + 1, "0128x")


class Node:
    def __init__(self, i, scores):
        self.name, self.scores = str(i), scores
        self.epoch, self.chain, self.removed = 1, list(range(len(scores))), []

    def call(self, method, params=None):
        if method == "getInfo":
            return dict(isSynced=True, p2pId=self.name)
        if method == "getPalwNodeStatus":
            ids = follow.gate.IDENTITY
            return dict(importSessionAvailable=True, pruningImportStable=True, importSessionPhase="idle",
                        consensusParamsId=ids["params"], consensusScheduleId=ids["schedule"],
                        importSessionEpoch=self.epoch, genesisHash=ids["genesis"])
        if method == "getBlockDagInfo":
            return dict(sink=block(len(self.scores) - 1), virtualDaaScore=self.scores[-1]+200)
        if method == "getVirtualChainFromBlock":
            pos = self.chain.index(int(params["startHash"], 16) - 1)
            return dict(addedChainBlockHashes=[block(j) for j in self.chain[pos+1:pos+3]],
                        removedChainBlockHashes=self.removed)
        h = params.get("hash", params.get("blockHash"))
        i = int(h, 16) - 1
        parent = block(i - 1) if i else "b" * 128
        if method == "getBlock":
            return dict(block=dict(header=dict(hash=h, daaScore=self.scores[i], blueScore=30100+i*2,
                                                palwStateRoot="c"*128, utxoCommitment="d"*128),
                                   verboseData=dict(hash=h, selectedParentHash=parent, isChainBlock=True)))
        if method == "getPalwStateCarriage":
            return dict(available=True, header=dict(hash=h), parentHeader=dict(hash=parent, daaScore=self.scores[max(i-1, 0)]),
                        offset=0, totalBytes=100, stateRoot="c"*128)
        raise AssertionError(method)


class TestFollow(unittest.TestCase):
    def setUp(self):
        self.profile = json.dumps(dict(palw_common_duty=dict(recovery_daa=24618, winner_registration_daa=24618))).encode()
        self.enterContext(patch.object(follow.gate, "PROFILE_SHA256", sha256(self.profile).hexdigest()))
        sample = snapshot(30000, 30000, block(0))
        for node in sample["nodes"]:
            node["selectedDaa"] = 30000
        self.origin = json.dumps(dict(diagnosticOnly=True, before=sample, after=sample)).encode()
        self.digest = sha256(self.origin).hexdigest()
        self.peers = [Node(i, [30000, 30000, 30088, 30099, 30101, 30101, 30102]) for i in range(4)]

    def read(self):
        return follow.collect(self.peers, self.profile, self.origin, self.digest)

    def test_paged_jump_and_equal_daa(self):
        report = self.read()
        self.assertTrue(report["reached"])
        self.assertEqual(report["targetDaa"], 30100)
        self.assertEqual(report["edge"]["child"]["block"], block(4))
        self.assertEqual(report["edge"]["parent"]["block"], block(3))
        self.assertFalse(report["activationAllowed"] or report["deploymentAuthorized"] or report["binaryUpdateVerified"])

    def test_exact_hit_and_unreached_despite_virtual(self):
        for p in self.peers:
            p.scores[4:] = [30100]
            p.chain = list(range(len(p.scores)))
        self.assertTrue(self.read()["reached"])
        for end in (4, 1):
            for p in self.peers:
                p.scores = p.scores[:end]
                p.chain = list(range(len(p.scores)))
            report = self.read()
            self.assertFalse(report["reached"])
            self.assertIsNone(report["edge"])

    def test_wrong_pin_or_profile(self):
        with self.assertRaisesRegex(ValueError, "wrong_capture"):
            follow.target(self.profile, self.origin+b" ", self.digest)
        with self.assertRaisesRegex(ValueError, "wrong_profile"):
            follow.target(self.profile+b" ", self.origin, self.digest)

    def test_missing_or_reordered_or_removed_path(self):
        for path in ([0,1,2], [0,1,1,2,3,4,5,6], [0,1,3,4,5,6], [0,1,2,3,4,6,5]):
            peers = deepcopy(self.peers)
            peers[-1].chain = path
            with self.assertRaises(ValueError):
                follow.collect(peers, self.profile, self.origin, self.digest)
        self.peers[0].removed = [block(8)]
        with self.assertRaises(ValueError):
            self.read()

    def test_peer_and_import_changes(self):
        peer = self.peers[-1]
        real = peer.call
        def changed(method, params=None):
            if method == "getVirtualChainFromBlock":
                peer.epoch = 2
            return real(method, params)
        with patch.object(peer, "call", changed), self.assertRaises(ValueError):
            self.read()
        peer.name = "0"
        with self.assertRaises(ValueError):
            self.read()

    def test_wrong_edge_or_origin(self):
        self.peers[1].scores[4] = 30100
        with self.assertRaises(ValueError):
            self.read()
        self.peers[1].scores[0] = 29999
        with self.assertRaisesRegex(ValueError, "changed_origin"):
            self.read()
