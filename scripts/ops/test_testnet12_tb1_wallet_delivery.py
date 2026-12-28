"""Offline checks only. No worker, signing, node, or retry."""
from copy import deepcopy
import json
from unittest import TestCase

import testnet12_tb1_edge_payments as pay
from test_testnet12_tb1_edge_paid_inputs import Fixture, f, h, packet, record


class Delivery(TestCase):
    def setUp(self):
        self.q = q = Fixture().quote()
        tx = packet(q)
        self.tid = f.transaction_hash(tx, identifier=True)
        self.j = j = record(q, tx, self.tid)
        self.url = "ws://127.0.0.1:51001"
        self.header = dict(hash=q["checkpoint"], palwStateRoot=h(53))
        scope = j["scope.json"]["binding"]
        target = dict(version=1, purpose="ordinary-wallet-send-v1", subject=scope,
                      genesis=q["genesis"], parameters=q["consensusParamsId"], schedule=q["consensusScheduleId"],
                      endpoint=f.jd(["service-wrpc-v1", self.url]), parent=q["checkpoint"],
                      headerCommitment=h(53), nativePostState=None, importEpoch=0)
        self.body = f.packet_bytes(tx)
        dispatch = dict(destination=target, binding=f.quote_binding(q),
                        signedPacket=f.jd(["ordinary-wallet-send-v1", list(self.body)]), attempt=1, remaining=0)
        j.update({"destination.json":target, "dispatch.json":dispatch, "ack.json":deepcopy(dispatch)})
        self.reply = {k:q[k] for k in ("from", "to", "amountSompi", "feeSompi", "changeSompi")}
        self.reply.update(ok=True, dryRun=False, inputs=1, txid=self.tid, alreadyInMempool=False, defaultAmount=False,
                          operationId=scope, submission="rpc-acknowledged", selectedAcceptance=None)

    def test_sorted_archive_reopens_with_exact_typed_quote(self):
        q = json.loads(f.encoded(self.q))
        self.assertEqual(f.wallet_packet(q, self.j), (self.tid,self.body))
        f.check_delivery(q, self.j, self.body, endpoint=self.url, header=self.header)
        f.check_reply(q, self.j, self.tid, self.reply)
        self.assertEqual(pay._packet(q, self.j)["inputs"][0]["previousOutpoint"], q["exactOutpoint"])

    def test_mixed_or_incomplete_evidence_is_not_a_legacy_completion(self):
        for name in list(self.j) + ["ready.json"]:
            changed = deepcopy(self.j)
            if name in changed:
                del changed[name]
            else:
                changed[name] = {}
            with self.subTest(name=name), self.assertRaises(ValueError):
                f.wallet_packet(self.q, changed)
        for key, v in dict(attempt=2, remaining=True, binding=h(91), signedPacket=h(92)).items():
            changed = deepcopy(self.j)
            for name in ("dispatch.json", "ack.json"):
                changed[name][key] = v
            with self.subTest(key=key), self.assertRaises(ValueError):
                f.wallet_packet(self.q, changed)

    def test_rpc_ack_does_not_confirm_a_payment(self):
        for key,v in dict(operationId=h(75), defaultAmount=True, submission="accepted", selectedAcceptance=True).items():
            with self.subTest(key=key), self.assertRaises(ValueError):
                f.check_reply(self.q, self.j, self.tid, dict(self.reply, **{key:v}))
        for options in [dict(endpoint=self.url+"/other"), dict(header=dict(self.header,palwStateRoot=h(42)))]:
            with self.assertRaises(ValueError):
                f.check_delivery(self.q, self.j, self.body, **options)
