from copy import deepcopy
from unittest import TestCase, skipUnless
from unittest.mock import patch

import testnet12_enrollment_review as review
import test_testnet12_mad2_dispatch as fixture
from testnet12_mad2_issuer import HOSTS

d = review.d


@skipUnless(fixture.owners.MLDSA87PrivateKey, "requires isolated ML-DSA-87")
class LaterReview(TestCase):
    def setUp(self):
        f = self.f = fixture.Dispatch()
        self.addCleanup(f.doCleanups)
        f.setUp()
        f.expected["cliSha256"] = "56"*32
        f.publish()
        self.req = d.document(f.calls[0])
        self.cp = dict(parent=f.tip, block="48"*64, daa=32003, parentDaa=32001, blue=901)
        self.edge = dict(sink=self.cp["block"], virtualDaa=32003)
        report = d.document(f.cli.return_value)
        report.update(reviewDaa=32003, selectedParent=f.tip, evidenceWindowDaa=64, plan=f.stage["admission_plan"])
        f.cli.return_value = d.canonical(report)
        f.cli.reset_mock()
        self.owners = d.read_owners.return_value[1]
        self.candidate = dict(blue=903, daa=32003, parents=[self.cp["block"]], palwStateRoot="12"*64,
                              heartbeat=dict(ordinary=0, ordinarySha256="ab"*32, combinedMass=[96906, 301944, 0]))
        f.template.return_value = self.candidate
        self.verified = dict(result=dict(tip=self.cp["block"], selectedDaa=32003, virtualDaa=32003,
            trail=dict(origin=f.tip, firstSelectedChild=self.cp["block"], tip=self.cp["block"], matchedTransactions=0, resendAuthorized=False)))

    def observe(self, host="IBM"):
        f = self.f
        return review.observe(f.rpc, host, f.stage, self.req, f.expected, f.root/"profile.json",
                              self.cp, self.edge, self.owners, dict(primary=True, companion=True))

    def peers(self):
        anchors = dict(point=self.cp["block"], origin=self.f.tip, firstSelectedChild=self.cp["block"],
                       parentFinalityPoint=self.f.parent, originStable=False, firstChildStable=False)
        return {h:dict(review=dict(deepcopy(self.observe(h)), finality=dict(anchors))) for h in HOSTS}

    def check(self, rows):
        return review.reconcile(rows, self.verified, self.f.stage, self.req, self.f.packet)

    def test_same_daa_merge_is_only_a_review(self):
        before = {p:p.read_bytes() for p in self.f.base.rglob("*") if p.is_file()}
        with patch.object(d, "_install", side_effect=AssertionError("installer invoked")):
            result = self.check(self.peers())
        self.assertEqual(before, {p:p.read_bytes() for p in self.f.base.rglob("*") if p.is_file()})
        self.assertEqual(result["verifiedOwnerConsents"], 4)
        self.assertFalse(any(result[k] for k in ("resendAuthorized", "signedPairReissued", "originalParentMatches",
                                                 "submissionConfirmed", "acceptanceConfirmed")))
        self.assertEqual(self.f.cli.call_count, 1)
        self.assertIn("review-mad2-enrollment", self.f.cli.call_args.args[0])
        self.assertNotIn("keys", result)

    def test_same_tip_fee_change_on_any_peer_invalidates_review(self):
        for host in HOSTS:
            for updated in (dict(primary=True), dict(primary=False, companion=True),
                            dict(primary=True, companion=1)):
                with self.subTest(host=host, updated=updated), patch.object(d, "check_inputs", return_value=updated) as probe:
                    self.assertRaisesRegex(ValueError, "fee inputs changed", self.observe, host)
                    probe.assert_called_once_with(self.f.rpc, self.cp, self.edge["virtualDaa"], d.MATURITY_DAA)

    def test_pending_spend_after_issuer_review_is_not_a_clear_receipt(self):
        seen = []
        def pending(*args):
            seen.append(self.f.cli.call_count)
            raise ValueError("approved fee input already pending")
        with patch.object(d, "check_inputs", side_effect=pending):
            self.assertRaisesRegex(ValueError, "already pending", self.observe)
        self.assertEqual(seen, [1])

    def test_changed_template_does_not_pass(self):
        self.f.template.side_effect = [self.candidate, dict(self.candidate, blue=904)]
        self.assertRaisesRegex(ValueError, "candidate changed", self.observe)

    def test_no_cross_tip_or_expired_review(self):
        for change in (dict(sink=self.f.tip), dict(virtualDaa=self.req["deadlineExclusive"])):
            with self.subTest(change=change), patch.dict(self.edge, change):
                self.assertRaises(ValueError, self.observe)
        self.f.cli.assert_not_called()

    def test_actual_role_and_signature_bytes(self):
        f = self.f
        for offset in (0, 8, 8+68, 8+68+2592, -1):
            txs = deepcopy(f.envelope["transactions"])
            raw = bytearray.fromhex(txs[1]["payload"])
            raw[offset] ^= 1
            txs[1]["payload"] = raw.hex()
            with self.subTest(offset=offset):
                self.assertRaises(ValueError, review.verify_owners, d.SERVICE_SEATS.read_bytes(),
                                  f.stage, self.req, self.owners, txs)

    def test_native_review_contract_and_parents(self):
        original = d.document(self.f.cli.return_value)
        for key, value in (("selectedParent", self.f.parent), ("reviewDaa", 32002), ("daa", 32002),
                           ("serviceUntilExclusive", 36097), ("evidenceWindowDaa", 65), ("plan", "03"*64),
                           ("authorityEnrolled", True), ("committeeConsentTransactionPresent", False)):
            with self.subTest(key=key):
                self.f.cli.return_value = d.canonical(dict(original, **{key:value}))
                self.assertRaises(ValueError, self.observe)

    def test_inconsistent_fleet_and_missing_scope(self):
        base = self.peers()
        for fields, value in ((("finality","originStable"), True), (("keys",), []), (("point","block"), self.f.tip), (("candidate","blue"), 902),
                              (("report",), "bc"*32), (("candidate","heartbeat","ordinary"), 1)):
            rows = deepcopy(base)
            target = rows["seat5"]["review"]
            for name in fields[:-1]:
                target = target[name]
            target[fields[-1]] = value
            with self.subTest(fields=fields):
                self.assertRaises(ValueError, self.check, rows)
        del base["IBM"]
        self.assertRaises(ValueError, self.check, base)

class AnchorTest(TestCase):
    def test_selected_parent_and_child_are_distinct(self):
        from unittest.mock import Mock
        peer = Mock()
        origin, child, root, tip = [f"{i:0128x}" for i in range(1, 5)]
        cp = dict(block=tip, daa=100)
        def response(anchor, stable, point=root):
            row = dict(point=tip, anchor=anchor, parentFinalityPoint=point, stable=stable)
            return dict(available=True, found=True, nowDaa=100, viewJson=d.canonical(row).decode())
        for a,b in [(False, False), (True, False), (True, True)]:
            peer.call.side_effect = [response(origin,a), response(child,b), response(root,True)]
            result = review.finality(peer, cp, origin, child)
            self.assertEqual((result["originStable"], result["firstChildStable"]), (a,b))
        for values in [[response(origin,False),response(child,True),response(root,True)],
                       [response(origin,True),response(child,False,origin)],
                       [response(origin,True),response(child,False),response(root,False)],
                       [response(child,True)], [response(origin,1)], [dict(response(origin,True),nowDaa=101)]]:
            peer.call.side_effect = values
            self.assertRaises(ValueError, review.finality, peer, cp, origin, child)
