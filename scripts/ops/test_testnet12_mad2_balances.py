"""Read-only balance and clock boundaries. No RPC, user keys or live endpoints."""
from copy import deepcopy
from hashlib import sha256
from unittest import TestCase
from unittest.mock import Mock, patch

import testnet12_mad2_balances as b
import testnet12_mad2_transport as t


class Tracked(TestCase):
    def setUp(self):
        self.dag = dict(network="testnet-12", sink="1"*128, virtualDaaScore=17,
                        virtualParentHashes=["1"*128, "2"*128])
        self.coins = dict(outpoints=[dict(outpoint="3"*128+":0", amount=1, present=True)],
                          reserveBalances=[dict(blockHash="4"*128, balanceSompi=0, known=True)])
        self.reply = dict(self.coins, available=True, virtualDaa=17, sink=self.dag["sink"])
        self.query = dict(reserveBlocks=["4"*128], outpoints=["3"*128+":0"])
        for name, obj in [("REFERENCE", self.reply), ("QUERY", self.query), ("BALANCES", self.coins)]:
            self.enterContext(patch.object(b, name, b.digest(obj)))
        self.service = dict(peer="p", importEpoch=9)
        self.who = self.service | b.gate.IDENTITY
        self.identity = self.enterContext(patch.object(b, "identity", return_value=self.who))
        self.peer = Mock()

    def run_read(self, *, last=None, response=None):
        self.peer.call.side_effect = [self.dag, response if response is not None else self.reply,
                                      last if last is not None else self.dag]
        return b.read(self.peer, self.query, dict(block=self.dag["sink"]), 17, self.service)

    def test_only_known_baseline_and_fixed_query(self):
        self.assertEqual(b.query(self.reply), self.query)
        self.assertRaises(ValueError, b.query, self.reply | dict(virtualDaa=18))
        with patch.dict(self.query, reserveBlocks=[]):
            self.assertRaises(ValueError, self.run_read)
        self.peer.call.assert_not_called()

    def test_tip_and_virtual_clocks_are_separate(self):
        for name, update in [("selected_tip_moved", dict(sink="9"*128)),
                             ("virtual_daa_moved", dict(virtualDaaScore=18)),
                             ("virtual_parents_moved", dict(virtualParentHashes=["1"*128])),
                             ("invalid_dag", dict(virtualDaaScore=True)),
                             ("invalid_dag", dict(virtualParentHashes=["1"*128]*2))]:
            self.assertRaisesRegex(b.Rejected, name, self.run_read, last=self.dag | update)
        value = self.run_read(last=self.dag | dict(virtualParentHashes=self.dag["virtualParentHashes"][::-1]))
        self.assertEqual(value["balancesSha256"], b.BALANCES)

    def test_unavailable_and_late_reads_do_not_certify_a_different_balance(self):
        for name, update in [("balances_unavailable", dict(available=False)),
                             ("acceptance_clock_mismatch", dict(sink="6"*128)),
                             ("acceptance_clock_mismatch", dict(virtualDaa=True)),
                             ("different_reward_set", dict(reserveBalances=[])),
                             ("different_reward_set", dict(outpoints=[{"outpoint":"wrong:1"}]))]:
            self.assertRaisesRegex(b.Rejected, name, self.run_read, response=self.reply | update)

    def test_changed_amount_type_script_flag_and_reserve(self):
        for field, update in [("outpoints", dict(amount=True)), ("outpoints", dict(amount=2)),
                              ("outpoints", dict(scriptHex="ff")), ("outpoints", dict(present=1)),
                              ("reserveBalances", dict(balanceSompi=1)), ("reserveBalances", dict(known=False))]:
            response = deepcopy(self.reply)
            response[field][0].update(update)
            self.assertRaisesRegex(b.Rejected, "tracked_balance_changed", self.run_read, response=response)

    def test_changed_import_or_peer(self):
        with patch.dict(self.service, peer="other"):
            self.assertRaisesRegex(b.Rejected, "different_service", self.run_read)
        self.identity.side_effect = [self.who, self.who | dict(importEpoch=10)]
        self.assertRaisesRegex(b.Rejected, "identity_changed", self.run_read)

    def test_four_unique_readers_and_common_balances_required(self):
        data = self.run_read()
        units = list(t.UNITS.values())
        rows = {u: dict(reader=dict(importEpoch=i, peerSha256=sha256(u.encode()).hexdigest()),
                        unit=u, signingAllowed=False, result=dict(unit=u, tracked=data, activationAllowed=False,
                                                                 signingAuthorized=False)) for i, u in enumerate(units)}
        b.verify_four(rows, units)
        with patch.dict(rows[units[0]], reader=rows[units[1]]["reader"]):
            self.assertRaisesRegex(ValueError, "duplicate", b.verify_four, rows, units)
        with patch.dict(rows[units[0]]["result"], tracked=data | dict(parentsSha256="e"*64)):
            self.assertRaisesRegex(ValueError, "disagree", b.verify_four, rows, units)
        with patch.dict(data, balancesSha256="e"*64):
            self.assertRaisesRegex(ValueError, "unverified", b.verify_four, rows, units)
        del rows[units[1]]
        self.assertRaisesRegex(ValueError, "need four", b.verify_four, rows, units)
