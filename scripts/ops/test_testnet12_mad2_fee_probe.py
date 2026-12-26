from copy import deepcopy
import unittest
from unittest.mock import Mock, patch

from test_testnet12_public_fence_preflight import snapshot
import testnet12_mad2_fee_probe as probe


class FeeObservation(unittest.TestCase):
    def setUp(self):
        self.pin = snapshot(30958, 30959, "a"*128)
        self.pin["checkpoint"]["parentDaa"] = 30957
        for node in self.pin["nodes"]:
            node["selectedDaa"] = 30958
        self.coins = [dict(outpoint=k, amount=v, present=True, blockDaaScore=30357, isCoinbase=True,
                           scriptHex=probe.SCRIPT[4:], scriptVersion=0) for k, v in probe.POINTS.items()]
        self.index = {c["outpoint"]: dict(amount=c["amount"], blockDaaScore=30357, isCoinbase=True,
                                           scriptPublicKey=probe.SCRIPT) for c in self.coins}
        self.reply = dict(outpoints=self.coins, reserveBalances=[], available=True, sink="a"*128, virtualDaa=30959)
        self.row = dict(coins=self.reply, spendableRead=self.index, status="observed",
                        producerFactsPoint=dict(chainPoint="a"*128, daaScore=30959))

    def review(self):
        return probe.review(self.pin, [self.row]*4, deepcopy(self.pin))

    def bound(self):
        self.coins[0].update(present=False, amount=0, blockDaaScore=0, scriptHex="", isCoinbase=False)
        del self.index[probe.BINDING_INPUT]
        return lambda: probe.review(self.pin, [self.row]*4, deepcopy(self.pin), after_binding=True)

    def test_spent_binding_and_remaining_inputs_are_distinct(self):
        current = self.bound()
        rows = current()["observedCandidates"]
        self.assertEqual([(r["role"], r["outpoint"]) for r in rows],
                         [("enrollment", probe.ENROLLMENT_INPUT), ("consent", probe.CONSENT_FEE_INPUT)])
        self.assertRaises(ValueError, self.review)
        for bad in (True, 0):
            with patch.dict(self.coins[0], present=bad):
                self.assertRaises(ValueError, current)
        with patch.dict(self.index, {probe.BINDING_INPUT: self.index[probe.CONSENT_FEE_INPUT]}):
            self.assertRaises(ValueError, current)

    def test_metadata_mismatch_or_non_mature_grant(self):
        current = self.bound()
        for coin in self.coins[1:]:
            for bad in (dict(present=False), dict(isCoinbase=False), dict(isCoinbase=1),
                        dict(blockDaaScore=30356), dict(blockDaaScore=30357.0),
                        dict(scriptVersion=True), dict(scriptHex=""), dict(amount=coin["amount"]+1)):
                with self.subTest(change=bad), patch.dict(coin, bad):
                    self.assertRaises(ValueError, current)
            with patch.dict(coin, blockDaaScore=30358), patch.dict(self.index[coin["outpoint"]], blockDaaScore=30358):
                self.assertRaisesRegex(ValueError, "not mature", current)

    def test_pre_signature_reader_rechecks_selected_parent_and_clock(self):
        self.bound()
        cp = self.pin["checkpoint"]
        tip = cp["block"]
        rpc = Mock()
        rpc.call.return_value = self.reply
        with patch.object(probe, "selected", side_effect=[dict(cp), dict(daa=cp["parentDaa"])]), \
             patch.object(probe, "spendable", return_value=self.index) as spendable, \
             patch.object(probe, "snapshot", return_value=(cp["parentDaa"],tip,30959)) as cut:
            self.assertEqual(probe.check_tip_fees(rpc, tip, 30959), self.index)
            self.assertEqual(len(spendable.call_args.args[1]), 1)
            self.assertEqual(spendable.call_args.args[2], (probe.CONSENT_FEE_INPUT,))
            for invalid in (0, True, 599, 601):
                self.assertRaises(ValueError, probe.check_inputs, rpc, cp, 30959, invalid)
            for bad in ((30958,tip,30959), (30957,"b"*128,30959), (30957,tip,30960)):
                cut.return_value = bad
                self.assertRaisesRegex(ValueError, "point moved", probe.check_inputs, rpc, cp, 30959, 600)

    def test_no_selection_or_authorization(self):
        result = self.review()
        self.assertEqual([r["ageAtParent"] for r in result["observedCandidates"]], [600]*3)
        self.assertFalse(any(result[k] for k in ("registrationInputSelected", "spendabilityProven",
                                                "reservationMadeByProbe", "enrollmentEligibilityProven")))

    def test_lock_read_must_agree_even_if_all_four_repeat_the_same_wrong_point(self):
        for fact in [None, {}, dict(chainPoint="b"*128, daaScore=30959), dict(chainPoint="a"*128, daaScore=30958),
                     dict(chainPoint="a"*128, daaScore=30959.0), dict(chainPoint="a"*128, daaScore=True)]:
            with self.subTest(fact=fact), patch.dict(self.row, producerFactsPoint=fact), self.assertRaises(ValueError):
                self.review()
        del self.row["producerFactsPoint"]
        with self.assertRaises(ValueError):
            self.review()

    def test_only_selected_parent_controls_maturity(self):
        for coin in self.coins:
            entry = self.index[coin["outpoint"]]
            for score, mint, valid in [(30358, True, False), (30957, False, False), (30956, False, True)]:
                change = dict(blockDaaScore=score, isCoinbase=mint)
                with patch.dict(coin, change), patch.dict(entry, change):
                    if valid:
                        self.review()
                    else:
                        with self.assertRaises(ValueError):
                            self.review()

    def test_wrong_or_incomplete_view(self):
        for points in (self.coins[:-1], self.coins[::-1], [self.coins[0]]*3):
            with patch.dict(self.reply, outpoints=points), self.assertRaises(ValueError):
                self.review()
        for item, key, bad in [(self.reply, "virtualDaa", 30958), (self.row, "status", "unknown"),
                               (self.coins[0], "present", 1), (self.coins[0], "scriptVersion", False),
                               (self.coins[2], "amount", True), (self.coins[2], "isCoinbase", 1),
                               (self.row, "spendableRead", {}), (self.coins[1], "scriptHex", "00"),
                               (self.index[probe.CONSENT_FEE_INPUT], "scriptPublicKey", "00")]:
            with self.subTest(key=key), patch.dict(item, {key: bad}), self.assertRaises(ValueError):
                self.review()

    def test_peer_disagreement_or_moving_checkpoint(self):
        other = deepcopy(self.row)
        other["coins"]["outpoints"][1]["isCoinbase"] = 1
        for rows in [[self.row]*3, [self.row]*3+[other]]:
            with self.assertRaises(ValueError):
                probe.review(self.pin, rows, self.pin)
        for key, value in [("importEpoch", 3), ("peer", "2"), ("selectedDaa", 30957)]:
            after = deepcopy(self.pin)
            after["nodes"][0][key] = value
            with self.assertRaises(ValueError):
                probe.review(self.pin, [self.row]*4, after)
        after = deepcopy(self.pin)
        after["checkpoint"]["parentDaa"] = 30958
        with self.assertRaises(ValueError):
            probe.review(self.pin, [self.row]*4, after)

    def test_live_collector_requires_all_three_and_propagates_lock_failure(self):
        clients = [Mock() for _ in range(4)]
        for peer in clients:
            peer.call.side_effect = lambda method, *args: ({"sink":"a"*128} if method=="getBlockDagInfo" else self.reply)
        with patch.object(probe, "observe", return_value=self.pin) as observe, \
             patch.object(probe, "spendable", return_value=self.index) as check:
            self.assertEqual(probe.collect(clients), self.review())
            self.assertEqual(observe.call_count, 2)
            self.assertTrue(all(c.kwargs["include_parent_daa"] for c in observe.call_args_list))
            self.assertEqual(check.call_count, 4)
            for call in check.call_args_list:
                self.assertEqual(call.args[2], (probe.CONSENT_FEE_INPUT,))
                self.assertEqual(len(call.args[1]), 2)
                self.assertEqual(call.kwargs, dict(expected_sink="a"*128, expected_virtual_daa=30959))
            check.side_effect = ValueError("pending")
            with self.assertRaisesRegex(ValueError, "pending"):
                probe.collect(clients)
