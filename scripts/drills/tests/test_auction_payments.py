"""Native clearing pair with mock queue, accepted outputs and UTXO responses."""
from copy import deepcopy
from pathlib import Path
import json
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from test_auction_round import observations, h
from auction_round import verify_pair
import auction_payments as pay


class AuctionPaymentTest(unittest.TestCase):
    def setUp(self):
        self.a, self.b = observations()
        self.report = verify_pair(self.a, self.b)
        self.prepare_queue()

    def prepare_queue(self):
        view = self.b["observations"][0]["order"]
        self.expected = pay.obligations(self.report, view["auction"]["orders"], 12, pay.seller_scheme(view))
        self.assertEqual(set(self.expected.values()), {(h(21), 10000), (h(22), 9025)})
        self.parents = [h(55), h(56), h(57), h(58)]
        self.views, self.blocks, self.points, self.accepted = {}, {}, {}, []
        self.blocks[h(55)] = dict(header=dict(daaScore=12))
        payments = [dict(key=k, owner=v[0], sompi=v[1]) for k, v in sorted(self.expected.items())]
        extra = [dict(key=h(i), owner=h(i+100), sompi=1) for i in range(1, 8)]
        for i, (witness, rows) in enumerate(zip(self.parents[1:], [extra + payments, payments[1:], []])):
            snap = deepcopy(view)
            snap.update(selected=self.parents[i], committedBy=witness, daa=12+i, root=h(i+80))
            snap["auction"]["payouts"] = [dict(row, scheduled=n < 8) for n, row in enumerate(rows)]
            self.views[witness] = snap
            txid = h(200+i)
            outputs = [dict(value=r["sompi"], scriptPublicKey="000076c440"+r["owner"]+"88a6") for r in rows[:8]]
            cb = dict(verboseData=dict(transactionId=txid), outputs=outputs)
            self.blocks[witness] = dict(header=dict(daaScore=13+i), verboseData=dict(selectedParentHash=self.parents[i]),
                                        transactions=[cb])
            if i < 2:
                self.accepted.append(dict(acceptingBlockHash=self.parents[i+2], acceptedTransactionIds=[txid]))
                self.points[f"{txid}:{len(outputs)-1}"] = dict(isCoinbase=True, amount=outputs[-1]["value"],
                    blockDaaScore=14+i, scriptPublicKey=outputs[-1]["scriptPublicKey"])
        self.history = [h(51), h(53), *self.parents]

    def read(self):
        tip = (("stable",), h(58), h(1), "1"*64)
        conn = Mock()
        conn.call.return_value = dict(p2pId="1")
        with patch.object(pay, "read_generation", return_value=tip), patch.object(pay, "chain_read", side_effect=[
              dict(addedChainBlockHashes=self.history),
              dict(addedChainBlockHashes=self.parents[1:], acceptedTransactionIds=self.accepted)]), patch.object(
              pay, "block_read", side_effect=lambda _, key, **opts: self.blocks[key]), patch.object(
              pay.subprocess, "check_output", side_effect=lambda cmd, **opts: json.dumps(self.views[cmd[-1]])), patch.object(
              pay, "rfc12_state_value", return_value=dict(virtualSelectedParent=h(58), pointStates=self.points)):
            return pay.verify_payments(conn, ["cli"], self.a, self.b, tip, "1")

    def test_two_block_queue_and_consumption(self):
        settled = self.read()["settlement"]
        self.assertEqual(settled["utxos"], self.points)
        self.assertEqual([b["due"] for b in settled["batches"]], [[k] for k in sorted(self.expected)])

    def test_seller_receipt_separates_identical_daa_and_keeps_the_buyer_refund(self):
        orders = self.b["observations"][0]["order"]["auction"]["orders"]
        receipt = pay.obligations(self.report, orders, 12, "market-seller-v1")
        self.assertEqual(receipt, pay.obligations(self.report, orders, 13, "market-seller-v1"))
        other = pay.obligations(dict(self.report, receipt=h(71)), orders, 12, "market-seller-v1")
        for previous in (other, self.expected):
            common = set(receipt) & set(previous)
            self.assertEqual([receipt[k] for k in common], [(h(21), 10000)])
            self.assertEqual(sorted(receipt.values()), sorted(previous.values()))
        with self.assertRaisesRegex(ValueError, "unknown seller"):
            pay.seller_scheme({"auction": {"sellerPayoutScheme": None}})

    def test_receipt_bound_queue_through_coinbase_and_unspent_output(self):
        for capture in (self.a, self.b):
            for row in capture["observations"]:
                row["order"]["auction"]["sellerPayoutScheme"] = "market-seller-v1"
        self.prepare_queue()
        settled = self.read()["settlement"]
        self.assertEqual(settled["queue"], self.expected)
        self.assertEqual(settled["utxos"], self.points)

    def test_payment_rejects_a_scheme_change_even_with_the_same_order_projection(self):
        self.views[h(57)]["auction"]["sellerPayoutScheme"] = "market-seller-v1"
        with self.assertRaisesRegex(ValueError, "wrong payout state"):
            self.read()

    def test_queue_overflow_is_not_paid_early(self):
        self.views[h(56)]["auction"]["payouts"][-1]["scheduled"] = True
        with self.assertRaisesRegex(ValueError, "prefix"):
            self.read()

    def test_duplicate_output_or_acceptance(self):
        self.accepted.append(self.accepted[0])
        with self.assertRaisesRegex(ValueError, "duplicate coinbase acceptance"):
            self.read()
        self.accepted.pop()
        outs = self.blocks[h(56)]["transactions"][0]["outputs"]
        outs.append(outs[-1])
        with self.assertRaisesRegex(ValueError, "duplicate coinbase output"):
            self.read()

    def test_recreated_payment_or_different_payee(self):
        self.views[h(58)]["auction"]["payouts"] = self.views[h(57)]["auction"]["payouts"]
        with self.assertRaisesRegex(ValueError, "reappeared"):
            self.read()
        self.views[h(58)]["auction"]["payouts"] = []
        self.views[h(57)]["auction"]["payouts"][0]["owner"] = h(33)
        with self.assertRaisesRegex(ValueError, "terms"):
            self.read()

    def test_missing_unspent_or_stale_branch(self):
        self.points.popitem()
        with self.assertRaisesRegex(ValueError, "unspent"):
            self.read()
        self.history.remove(h(55))
        with self.assertRaisesRegex(ValueError, "selected chain"):
            self.read()

    def test_two_equal_buyer_refunds_have_two_outpoints(self):
        rows = {h(1): (h(21), 100), h(2): (h(21), 100)}
        cb = dict(verboseData=dict(transactionId=h(11)), outputs=[
            dict(value=100, scriptPublicKey="000076c440"+h(21)+"88a6")]*2)
        self.assertEqual(len(pay.outputs(cb, rows, list(rows))[1]), 2)
        with self.assertRaises(ValueError):
            pay.outputs(cb, rows, [h(1)])
