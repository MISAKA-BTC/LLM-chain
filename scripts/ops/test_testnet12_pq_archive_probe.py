"""Selected body projection checks. No DB or live endpoint."""
from copy import deepcopy
import unittest

import testnet12_pq_archive_probe as probe


def word(i):
    return f"{i:0128x}"


class Peer:
    def __init__(self, name):
        self.name = name
        self.status = dict(genesisHash=probe.IDENTITY["genesis"], consensusParamsId=probe.IDENTITY["params"],
                           consensusScheduleId=probe.IDENTITY["schedule"], importSessionEpoch=1,
                           importSessionPhase="idle", importSessionAvailable=True, pruningImportStable=True)
        self.rows = {}
        previous = None
        for i, block in enumerate([self.status["genesisHash"], *map(word, range(1, 6))]):
            h = dict(hash=block, daaScore=i // 2, blueScore=i, parentsByLevel=[[previous]] if i else [],
                     palwStateRoot=word(40+i), utxoCommitment=word(50+i))
            v = dict(hash=block, blueScore=i, selectedParentHash=previous, isChainBlock=True,
                     isHeaderOnly=False, transactionIds=[word(100+i)])
            self.rows[block] = dict(header=h, verboseData=v, transactions=[])
            previous = block

    def call(self, method, params=None):
        if method == "getInfo":
            return dict(p2pId=self.name, isSynced=True)
        if method == "getPalwNodeStatus":
            return deepcopy(self.status)
        if method == "getBlock" and params["includeTransactions"] is False:
            return deepcopy(dict(block=self.rows[params["hash"]]))
        raise AssertionError(method)


class ProbeTest(unittest.TestCase):
    def setUp(self):
        self.fleet = [Peer(c) for c in "abcd"]
        cp = dict(probe.IDENTITY, block=word(4), parent=word(3), daa=2, blue=4,
                  palwCommitment=word(44), parentStateRoot=word(44), utxoCommitment=word(54))
        nodes = [dict(probe.IDENTITY, peer=p.name, sink=word(4), importEpoch=1, virtualDaa=2) for p in self.fleet]
        record = dict(checkpoint=cp, nodes=nodes, observedAt="2026-12-17T01:05:00+00:00")
        self.capture = dict(before=record, after=deepcopy(record))
        self.origin = dict(checkpoint=deepcopy(cp), captureSha256="a"*64, vestingRoot=word(45),
                           postInventory=dict(child=word(5), captureSha256="b"*64))

    def collect(self):
        return probe.collect(self.fleet, self.capture, self.origin, word(1), [word(2), word(3)])

    def test_positive_sample_never_proves_history(self):
        result = self.collect()
        self.assertEqual(result["missingOnAll"], [])
        self.assertEqual(result["samples"][2]["count"], 1)
        for field in ("historyVerified", "settlementVerified", "activationAllowed"):
            self.assertIs(result[field], False)

    def test_pruned_and_absent_not_empty(self):
        for i, peer in enumerate(self.fleet):
            peer.rows[word(1)]["verboseData"].update(isHeaderOnly=i != 0, transactionIds=[])
        report = self.collect()
        self.assertEqual(report["missingOnAll"], [word(1)])
        self.assertEqual(report["samples"][1]["peers"], ["noTransactionIds"] + ["headerOnly"] * 3)
        self.assertIsNone(report["samples"][1]["count"])

    def test_inconsistent_projection_or_identity(self):
        for mutation in (dict(isChainBlock=1), dict(isHeaderOnly=True), dict(blueScore=True),
                         dict(selectedParentHash=word(1)), dict(hash=word(5)), dict(transactionIds=[word(99)]),
                         dict(transactionIds=[word(99)] * 2)):
            with self.subTest(mutation=mutation):
                peer = self.fleet[1] = Peer("b")
                peer.rows[word(3)]["verboseData"].update(mutation)
                with self.assertRaises(ValueError):
                    self.collect()

    def test_import_reorg_and_child_binding(self):
        self.fleet[1].status.update(importSessionEpoch=True)
        with self.assertRaises(ValueError):
            self.collect()
        self.fleet[1] = Peer("a")
        with self.assertRaises(ValueError):
            self.collect()
        self.fleet[1] = Peer("b")
        self.origin["vestingRoot"] = word(80)
        with self.assertRaises(ValueError):
            self.collect()

    def test_different_body_unrelated_to_chain_is_rejected(self):
        for p in self.fleet:
            p.rows[word(3)]["verboseData"]["selectedParentHash"] = word(1)
            p.rows[word(3)]["header"]["parentsByLevel"] = [[word(1)]]
        with self.assertRaisesRegex(ValueError, "adjacent"):
            self.collect()
