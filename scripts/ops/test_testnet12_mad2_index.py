"""Isolated fee reads, with separate controller and index transports."""
from copy import deepcopy
from types import SimpleNamespace
from unittest import TestCase
from unittest.mock import patch

import smol_admission_carriers as c
import testnet12_mad2_index as idx


class Index(TestCase):
    def setUp(self):
        self.sink = "12"*64
        self.dag = dict(network="testnet-12", sink=self.sink, virtualDaaScore=1500)
        self.who = dict(peer="issuer", genesis=c.TESTNET12_GENESIS, importEpoch=1)
        self.enterContext(patch.object(idx, "identity", return_value=self.who))
        self.rows = []
        self.coins = []
        for n in (1, 2, 3):
            point = dict(transactionId="32"*64, index=n)
            entry = dict(amount=100+n, scriptPublicKey=c.SCRIPT, blockDaaScore=10, isCoinbase=False)
            self.rows.append(dict(outpoint=point, utxoEntry=entry))
            if n != 2:
                self.coins.append(dict(outpoint=c.point(point), present=True, amount=100+n, scriptVersion=0,
                                       scriptHex=c.SCRIPT[4:], blockDaaScore=10, isCoinbase=False))
        self.keys = [c.point(row["outpoint"]) for row in self.rows[::2]]
        self.mem = []
        self.locks = [c.REGISTRANT_BOND]
        self.bond = False
        self.remote = SimpleNamespace(call=self.remote_call)
        self.peer = c.FeeIndexPeer(SimpleNamespace(call=self.call), self.fetch)
        self.reads = 0

    def call(self, name, args=None):
        if name == "getServerInfo":
            return dict(isSynced=True)
        if name == "getBlockDagInfo":
            return self.dag
        if name == "getPalwAcceptanceReads":
            self.assertEqual(args, dict(reserveBlocks=[], outpoints=self.keys))
            return dict(available=True, sink=self.sink, virtualDaa=1500, reserveBalances=[], outpoints=self.coins)
        if name == "getMempoolEntriesByAddresses":
            return dict(entries=self.mem)
        if name == "getPalwProducerFacts":
            return dict(available=True, bondKnown=True, classId=c.CLASS, lockedBondOutpoints=self.locks,
                        chainPoint=self.sink, daaScore=1500)
        if name == "getStakeBond":
            return dict(available=self.bond)
        self.fail(name)

    def remote_call(self, name, args=None):
        if name == "getUtxosByAddresses":
            self.assertEqual(args, dict(addresses=[c.ADDRESS]))
            self.reads += 1
            return dict(entries=list(reversed(self.rows)))
        return self.call(name, args)

    def fetch(self, raw):
        return idx.project(self.remote, raw)

    def spendable(self):
        return c.spendable(self.peer, [dict(point=self.rows[0]["outpoint"])], (self.keys[1],),
                           expected_sink=self.sink, expected_virtual_daa=1500)

    def test_scans_all_rows_on_host_for_each_read(self):
        expected = {c.point(r["outpoint"]): r["utxoEntry"] for r in self.rows[::2]}
        self.assertEqual(self.spendable(), expected)
        self.assertEqual(self.spendable(), expected)
        self.assertEqual(self.reads, 2)

    def test_missing_duplicate_or_wrong_coin(self):
        for field, bad in (("amount", 51), ("blockDaaScore", True), ("scriptPublicKey", "0000"), ("isCoinbase", 0)):
            with patch.dict(self.rows[-1]["utxoEntry"], {field: bad}), self.assertRaises(ValueError):
                self.spendable()
        self.rows.append(deepcopy(self.rows[-1]))
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.spendable()
        self.rows = self.rows[:2]
        with self.assertRaisesRegex(ValueError, "missing"):
            self.spendable()

    def test_stale_projection_and_replaced_peer(self):
        def tamper(raw):
            result = idx.document(self.fetch(raw))
            result["request"]["node"]["importEpoch"] += 1
            return idx.canonical(result)
        self.peer.fetch = tamper
        with self.assertRaisesRegex(ValueError, "different index request"):
            self.spendable()
        self.peer.fetch = self.fetch
        def move(peer):
            return dict(self.who, importEpoch=2) if peer is self.remote else self.who
        with patch.object(idx, "identity", side_effect=move), self.assertRaisesRegex(ValueError, "index peer"):
            self.spendable()
        with patch.dict(self.dag, virtualDaaScore=1501), self.assertRaisesRegex(ValueError, "clock"):
            self.spendable()

    def test_pending_and_locked_grants_still_fail(self):
        self.bond = True
        self.assertRaisesRegex(ValueError, "stake bond", self.spendable)
        self.bond = False
        self.locks.append(self.keys[0])
        self.assertRaisesRegex(ValueError, "locked or reserved", self.spendable)
        self.locks.pop()
        tx = dict(inputs=[dict(previousOutpoint=self.rows[-1]["outpoint"])])
        self.mem.append(dict(sending=[], receiving=[dict(transaction=tx)]))
        self.assertRaisesRegex(ValueError, "already pending", self.spendable)
