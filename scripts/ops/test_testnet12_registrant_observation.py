"""Synthetic read-only observations. Never connect to a network."""
from copy import deepcopy
import json
import unittest
from unittest.mock import patch

import testnet12_registrant_observation as obs

CP = dict(block="aa"*64, daa=1000, virtualDaa=1001, nowDaa=1001)


def output(n, daa=1, coinbase=False, amount=777):
    return dict(outpoint=dict(transactionId="ab"*64, index=n),
                utxoEntry=dict(amount=amount, isCoinbase=coinbase, blockDaaScore=daa, scriptPublicKey="0000aa"))


class Peer:
    def __init__(self):
        self.rows = [output(0)]
        self.pending = []
        self.stake = False
        self.ledger = {}
        self.changes = False
        self.cursor = ""
        self.mismatch = False

    def call(self, method, args):
        if method == "getUtxosByAddressPage":
            if args["cursor"]:
                return dict(entries=[output(1)], nextCursor=self.cursor)
            return dict(entries=deepcopy(self.rows), nextCursor=self.cursor)
        if method == "getUtxosByAddresses":
            return dict(entries=[] if self.mismatch else deepcopy(self.rows))
        if method == "getMempoolEntriesByAddresses":
            assert args["includeOrphanPool"] and not args["filterTransactionPool"]
            inputs = [dict(previousOutpoint=p) for p in self.pending]
            return dict(entries=[dict(sending=[], receiving=[dict(transaction=dict(inputs=inputs))])])
        if method == "getStakeBond":
            return dict(available=self.stake)
        if method == "getPalwAcceptanceReads":
            coins = []
            for r in self.rows:
                key = obs.point(r["outpoint"])
                if key in args["outpoints"]:
                    coin = dict(r["utxoEntry"], present=True, outpoint=key, scriptVersion=0, scriptHex="aa")
                    coin.update(self.ledger)
                    coins.append(coin)
            if self.changes:
                self.pending.append(self.rows[0]["outpoint"])
            return dict(available=True, sink=CP["block"], virtualDaa=1001, reserveBalances=[], outpoints=coins)
        raise AssertionError(method)


class RegistrantTest(unittest.TestCase):
    def setUp(self):
        self.p = Peer()

    def check(self, locks=()):
        return obs.inspect_outputs(self.p, "dummy", "0000aa", set(locks), CP)

    def test_not_selected_or_identified(self):
        r = self.check()
        self.assertEqual(r["unexcluded"], 1)
        self.assertNotIn("amount", json.dumps(r))
        self.assertNotIn("ab"*64, json.dumps(r))

    def test_pending_bond_and_consent(self):
        self.p.rows.extend([output(1), output(2)])
        self.p.pending.append(self.p.rows[0]["outpoint"])
        tx, idx = obs.CONSENT_FEE_INPUT.split(":")
        self.p.rows[2]["outpoint"] = dict(transactionId=tx, index=int(idx))
        r = self.check([obs.point(self.p.rows[1]["outpoint"])])
        self.assertEqual((r["pending"], r["held"], r["checked"]), (1, 1, 0))

    def test_maturity(self):
        self.p.rows = [output(0, 400, True), output(1, 401, True), output(2, 1000), output(3, amount=0)]
        self.assertEqual(self.check()["checked"], 1)

    def test_stake(self):
        self.p.stake = True
        self.assertEqual(self.check()["unexcluded"], 0)
        for self.p.stake in [None, 0, "false"]:
            self.assertRaises(ValueError, self.check)

    def test_bad_coin(self):
        for bad in [dict(amount=True), dict(isCoinbase=0), dict(scriptPublicKey="0000ab"), dict(blockDaaScore=-1)]:
            self.p.rows = [output(0)]
            self.p.rows[0]["utxoEntry"].update(bad)
            self.assertRaises(ValueError, self.check)

    def test_duplicate_and_repeated_cursor(self):
        self.p.rows.append(output(0))
        self.assertRaisesRegex(ValueError, "bad indexed output", self.check)
        self.p.rows.pop()
        self.p.cursor = "next"
        self.assertRaisesRegex(ValueError, "pagination", self.check)

    def test_two_indexes_and_mempool(self):
        self.p.mismatch = True
        self.assertRaises(ValueError, self.check)
        self.p.mismatch = False
        self.p.changes = True
        self.assertRaisesRegex(ValueError, "mempool changed", self.check)

    def test_acceptance_disagrees(self):
        for self.p.ledger in [dict(amount=776), dict(present=False), dict(isCoinbase=0), dict(scriptVersion=1),
                              dict(blockDaaScore=2), dict(outpoint="different")]:
            self.assertRaises(ValueError, self.check)

    def test_peer_identity_overlap_and_equality(self):
        rows = [dict(start=1, end=4, who=dict(peer=str(i)), result=dict(point=CP.copy())) for i in range(4)]
        for n in [3, 4]:
            result = obs.summarize(rows[:n])
            self.assertTrue(result["diagnosticOnly"])
            for key in ["spendabilityProven", "feeInputSelected", "signingAuthorized", "parentCarriageVerified"]:
                self.assertFalse(result[key])
        self.assertRaises(ValueError, obs.summarize, rows[:2])
        self.assertRaises(ValueError, obs.summarize, rows[:2]+rows[:1])
        self.assertRaises(ValueError, obs.summarize, rows[:2]+[dict(rows[2], start=5, end=6)])
        rows[-1]["result"]["point"]["block"] = "bb"*64
        self.assertRaises(ValueError, obs.summarize, rows)

    def test_binding_and_point(self):
        ref = dict(classId="cc"*64, containerBinding=dict(containerRoot="dd"*64, boundDaa=50), artifactRoot="ff"*64)
        valid = dict(kind="palwMad2Admission", selectedBlock=CP["block"], selectedDaa=CP["daa"], nowDaa=CP["nowDaa"],
                     model=dict(containerBinding=ref["containerBinding"], registeredTirInventoryRoot=ref["artifactRoot"]))
        for bad in [dict(selectedBlock="bb"*64), dict(nowDaa=1000), dict(model=dict(valid["model"], containerBinding=None))]:
            with patch.object(obs, "admission_read", return_value=dict(valid, **bad)):
                self.assertRaisesRegex(ValueError, "wrong binding", obs.registrant, self.p, CP, ref)


if __name__ == "__main__":
    unittest.main()
