"""Four in-memory RPCs. No keys, transport or signatures."""
from unittest import TestCase
from unittest.mock import patch

import testnet12_tb1_selected_funding as funding
from test_testnet12_first_exec import BLOCK, PROFILE, Reader


class FeePeer(Reader):
    def __init__(self, i, payer, points):
        super().__init__(i, None, None)
        self.coins = {k:dict(amount=800, blockDaaScore=123, isCoinbase=False,
                             scriptPublicKey="000076c440"+payer+"88a6") for k in points}
        self.change = {}
        self.locked = []
        self.stake = False
        self.pending = set()
        self.batches = []

    def call(self, method, params=None):
        if method == "getPalwProducerFacts":
            return dict(available=True, chainPoint=BLOCK, lockedBondOutpoints=self.locked)
        if method == "getStakeBond":
            return dict(available=self.stake)
        if method == "getPalwAcceptanceReads":
            points = params["outpoints"]
            self.batches.append(len(points))
            rows = []
            for k in points:
                entry = self.coins[k]
                row = dict(outpoint=k, present=True, scriptVersion=0, scriptHex=entry["scriptPublicKey"][4:],
                           blockDaaScore=entry["blockDaaScore"], amount=entry["amount"], isCoinbase=entry["isCoinbase"])
                row.update(self.change)
                rows.append(row)
            return dict(available=True, sink=BLOCK, virtualDaa=34240, reserveBalances=[], outpoints=rows)
        return super().call(method, params)


class HolderFunding(TestCase):
    def setUp(self):
        payer = "33"*64
        self.points = ["aa"*64+":"+str(i) for i in range(65)]
        self.groups = [(payer, self.points[i::4]) for i in range(4)]
        self.peers = [FeePeer(i, payer, self.points) for i in range(4)]
        self.pins = [dict(peer.pin) for peer in self.peers]

    def observe(self):
        with patch.object(funding, "index", side_effect=lambda peer, *a: (peer.coins, peer.pending)):
            return funding.observe(self.peers, self.pins, PROFILE, self.groups)

    def test_four_rechecked_distinct_imports_and_bounded_batches(self):
        result = self.observe()
        self.assertTrue(result["selectedSourcesVerified"])
        self.assertEqual((result["amountSompi"], result["outpoints"]), (65*800, 65))
        self.assertFalse(result["signingAuthorized"] or result["paymentAuthorized"] or result["journalReservationsVerified"])
        self.assertIsNone(result["recurringFeeQuoteSompi"])
        self.assertTrue(all(p.batches == [64, 1] and p.reads == 2 for p in self.peers))

    def test_conflicts_and_mismatch(self):
        bad = self.peers[-1]
        for change in (dict(locked=self.points[:1]), dict(pending={self.points[1]}), dict(stake=True),
                       dict(change=dict(present=False)), dict(change=dict(scriptHex="00")),
                       dict(change=dict(amount=1)), dict(change=dict(blockDaaScore=False)),
                       dict(change=dict(isCoinbase=True)), dict(change=dict(outpoint=self.points[1]))):
            with self.subTest(change=change), patch.dict(bad.__dict__, change), self.assertRaises(ValueError):
                self.observe()
        with patch.dict(bad.coins[self.points[0]], amount=805), self.assertRaisesRegex(ValueError, "different selected"):
            self.observe()
        with patch.dict(bad.coins[self.points[0]], blockDaaScore=34240, isCoinbase=True), self.assertRaises(ValueError):
            self.observe()

    def test_no_duplicate_or_changed_pin(self):
        self.groups[-1][1].append(self.points[0])
        with self.assertRaisesRegex(ValueError, "repeated"):
            self.observe()
        self.groups[-1][1].pop()
        self.pins[2]["importEpoch"] += 1
        with self.assertRaisesRegex(ValueError, "inventory"):
            self.observe()

    def test_changed_import_during_read(self):
        bad = self.peers[2]
        call = bad.call
        def change(method, params=None):
            if method == "getStakeBond":
                bad.pin["importEpoch"] = 99
            return call(method, params)
        with patch.object(bad, "call", side_effect=change), self.assertRaisesRegex(ValueError, "changed"):
            self.observe()
