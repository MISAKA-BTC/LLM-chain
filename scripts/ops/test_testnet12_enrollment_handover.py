"""Two private temporary journals, simulated four-peer and local RPC snapshots."""
from copy import deepcopy
from hashlib import sha256
from unittest import TestCase, skipUnless
from unittest.mock import patch

import testnet12_enrollment_handover as h
import test_testnet12_enrollment_custody as setup

d = h.d


@skipUnless(setup.fixture.owners.MLDSA87PrivateKey, "requires isolated ML-DSA-87")
class Handover(TestCase):
    def setUp(self):
        case = setup.Custody()
        self.addCleanup(case.doCleanups)
        case.setUp()
        f = self.f = case.f
        self.point = point = d.signing_point(f.stage, f.live)
        issue = dict(request=dict(stage=f.stage, owners=f.replies, tip=f.tip, virtual=point["virtual"],
                     parent=f.parent, commitment=f.cp["palwCommitment"]), pointSha256=h.digest(point))
        d.exclusive(f.db.with_name(f"{f.db.name}.first-issue-{f.tip}-{point['virtual']}.json"), issue)
        case.r["issuanceSha256"] = h.digest(issue)
        hold = case.run_hold()
        self.custody = dict(issuer=f.expected,withdrawal=hold)
        self.fleet = deepcopy(point["services"])
        self.ibm = self.fleet[d.UNITS["IBM"]]
        self.ibm["service"].update(generationSha256="bb"*32,peer="restarted")
        self.record = record = deepcopy(case.r)
        record["scopeSha256"] = h.digest(["T12/enrollment/held/v1",hold["scopeSha256"],self.ibm,hold])
        record["withdrawalSha256"] = h.digest(hold)
        v = record["candidateReview"]
        v["point"].update(blue=903,parent="51"*64,parentDaa=32002)
        v.update(nativeReviewSha256="86"*32,candidate=dict(blue=904,daa=32004,parents=[v["point"]["block"]],
                 palwStateRoot="87"*64),issuerHeartbeat=dict(ordinary=0,ordinarySha256=sha256(b"").hexdigest(),
                 combinedMass=[96906,301944,0]))
        local = deepcopy(record["result"])
        local["trail"].update(segmentStart=local["tip"],segmentEdges=0,segmentBodies=1)
        self.row = dict(result=local,seal=record["seal"],review=dict(point=deepcopy(v["point"]),
            finality=deepcopy(v["finality"]),candidate=dict(v["candidate"],heartbeat=deepcopy(v["issuerHeartbeat"])),
            report=v["nativeReviewSha256"]))
        self.peer = self.enterContext(patch.object(h.audit,"check_peer",return_value=self.row))
        self.controller = f.db.with_name(f.db.name+"."+h.JOURNAL)
        self.issuer = f.base/h.JOURNAL

    def receive(self,host,message,retain=True):
        return h.receive(host,message,self.f.stage,self.fleet,{d.UNITS["IBM"]:{}},[],self.custody,b"fixture",
                         raw=d.canonical(self.record),pin=h.digest(self.record),retain=retain)

    def send(self,invoke=None):
        return h.transfer(self.f.db,self.f.stage,self.fleet,self.f.packet,self.point,self.custody,
                          raw=d.canonical(self.record),pin=h.digest(self.record),
                          preview=lambda host,msg:self.receive(host,msg,False),invoke=invoke or self.receive)

    def test_same_request_only_no_live_inbox(self):
        reply = self.send()
        self.assertFalse(reply["mailboxInstalled"] or reply["resendAuthorized"])
        self.assertEqual(self.controller.read_bytes(),self.issuer.read_bytes())
        self.assertNotIn(b"signatureScript",self.issuer.read_bytes())
        self.assertFalse(d.PACKET.parent.exists())
        self.assertRaisesRegex(ValueError,"already attempted",self.send)
        self.assertRaisesRegex(ValueError,"existing candidate",self.receive,"IBM",self.controller.read_bytes())
        self.assertEqual(self.peer.call_count,2)

    def test_uncertain_response_does_not_repeat(self):
        def lose(host,message):
            self.receive(host,message)
            raise TimeoutError
        self.assertRaises(TimeoutError,self.send,lose)
        self.assertTrue(self.issuer.exists())
        self.assertRaisesRegex(ValueError,"already attempted",self.send)

        def recover():
            return h.recover(self.f.db,self.f.stage,self.fleet,self.f.packet,self.point,self.custody,
                             raw=d.canonical(self.record),pin=h.digest(self.record),
                             fetch=lambda host,key:h.inspect_receipt(host,self.f.stage,self.custody,key))
        with patch.object(h,"receive",side_effect=AssertionError("resend")):
            self.assertTrue(recover()["retained"])
            self.issuer.write_bytes(b"{}")
            self.assertRaisesRegex(ValueError,"different issuer",recover)
            self.issuer.unlink()
            self.assertRaises(FileNotFoundError,recover)
            self.assertFalse(self.issuer.exists())
        self.assertEqual(self.peer.call_count,2)

    def test_changed_parent_set_before_local_receipt(self):
        self.row["review"]["candidate"]["parents"] = ["66"*64]
        self.assertRaisesRegex(ValueError,"template changed",self.send)
        self.assertFalse(self.issuer.exists())
        self.assertFalse(self.controller.exists())

    def test_changed_after_preview_preserves_controller_intent(self):
        def move(host,message):
            self.row["review"]["candidate"]["blue"] += 1
            return self.receive(host,message)
        self.assertRaisesRegex(ValueError,"template changed",self.send,move)
        self.assertFalse(self.issuer.exists())
        self.assertTrue(self.controller.is_file())
        self.assertRaisesRegex(ValueError,"already attempted",self.send)

    def test_changed_fee_view(self):
        self.row["result"]["inputSha256"] = "54"*32
        self.assertRaisesRegex(ValueError,"chain changed",self.send)
        self.assertFalse(self.issuer.exists())

    def test_reject_expired_or_unsettled_before_any_intent(self):
        v = self.record["candidateReview"]
        for row,key,value in [(v["finality"],"firstChildStable",False),(v,"signedPairReissued",True),
                              (self.record["result"],"virtualDaa",self.record["deadlineExclusive"]),
                              (v["issuerHeartbeat"],"combinedMass",[96906,500001,0])]:
            with self.subTest(key=key), patch.dict(row,{key:value}):
                self.assertRaises(ValueError,self.send)
                self.assertFalse(self.controller.exists())
        self.peer.assert_not_called()
