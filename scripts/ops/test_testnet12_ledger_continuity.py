from hashlib import sha256
import json
import unittest
from unittest.mock import patch

import testnet12_ledger_continuity as ledger
import testnet12_ordinary_launcher as launch
from test_testnet12_ordinary_follow import Node, block


class Peer(Node):
    mismatch = ""
    reads = 0

    def call(self, method, params=None):
        result = super().call(method, params)
        if method == "getPalwStateCarriage":
            result["bytes"] = ("bb" if self.mismatch == "data" else "aa") * 100
        if method == "getBlock" and params["hash"] == block(0):
            self.reads += 1
            if self.mismatch == "utxo":
                result["block"]["header"]["utxoCommitment"] = "f"*128
            if self.mismatch == "reorg" and self.reads == 2:
                result["block"]["verboseData"]["isChainBlock"] = False
        return result


class Ledger(unittest.TestCase):
    def setUp(self):
        self.services = {}
        self.peers = {}
        for i, unit in enumerate(ledger.PORTS):
            self.peers[unit] = Peer(i, [31068, 31069])
            svc = dict(peer=str(i), importEpoch=1, generationSha256="a"*64, appdirSha256="b"*64,
                       archivalFlag=False, jsonAndBorshOwned=True, externalWalOverride=False)
            self.services[unit] = dict(unit=unit, sourceCommit=launch.CANDIDATE, binarySha256="e"*64,
                                       service=svc, argumentsMatched=True, diagnosticOnly=True,
                                       inheritedCheckpointMismatch=False, profileSha256=launch.previous.PROFILE,
                                       declarationsSha256=launch.MANIFEST)
        self.one = self.peers[launch.IBM]
        cp = dict(ledger.selected(self.one, block(0)), **ledger.gate.IDENTITY, parentStateRoot="c"*128)
        self.one.reads = 0
        self.origin = dict(checkpoint=cp, carriage=ledger.pinned_carriage(self.one, block(0)), economic={"live": 1})
        self.enterContext(patch.object(ledger, "economic_snapshot",
                                      lambda p, cp: {"live": 3 if p.mismatch == "counter" else 2}))

    def collect(self, pin=None):
        raw = json.dumps(self.origin).encode()
        return ledger.collect(self.peers, lambda: self.services, raw, pin or sha256(raw).hexdigest(),
                              source=launch.CANDIDATE, binary="e"*64)

    def test_tip_advanced(self):
        result = self.collect()
        self.assertFalse(result["sameTipAccountingCompared"])
        self.assertFalse(result["fullAssetConservationVerified"])
        self.assertEqual(result["result"]["matchedUnits"], 4)
        self.assertEqual(result["checkpoint"]["daa"], 31069)

    def test_same_block(self):
        for peer in self.peers.values():
            peer.scores.pop()
        with self.assertRaisesRegex(ValueError, "same-tip"):
            self.collect()
        self.origin["economic"]["live"] = 2
        self.assertTrue(self.collect()["sameTipAccountingCompared"])

    def test_historical_changes_and_peer_accounting(self):
        for mode in ("utxo", "data", "reorg", "counter"):
            with self.subTest(mode=mode), self.assertRaises(ValueError):
                self.one.mismatch = mode
                self.one.reads = 0
                self.collect()

    def test_wrong_baseline_or_endpoint(self):
        with self.assertRaisesRegex(ValueError, "untrusted"):
            self.collect("0"*64)
        a, b = list(self.peers)[:2]
        self.peers[a], self.peers[b] = self.peers[b], self.peers[a]
        with self.assertRaisesRegex(ValueError, "unit endpoint"):
            self.collect()
