"""Real isolated fee and custody journals. Simulated issuer transport and fleet."""
from unittest import TestCase, skipUnless
from unittest.mock import patch
from hashlib import sha256

import test_testnet12_enrollment_handover as fixture
import testnet12_enrollment_delivery as delivery
import testnet12_mad2_recheck as fleet

h = delivery.h
d = h.d


@skipUnless(fixture.setup.fixture.owners.MLDSA87PrivateKey, "requires isolated ML-DSA-87")
class Delivery(TestCase):
    def setUp(self):
        c = self.c = fixture.Handover()
        self.addCleanup(c.doCleanups)
        c.setUp()
        c.send()
        f = c.f
        self.args = (f.db,f.stage,c.fleet,f.packet,c.point,c.custody)
        self.options = dict(raw=d.canonical(c.record),pin=h.digest(c.record))
        self.path = f.db.with_name(f.db.name+"."+delivery.INTENT)
        self.calls = []

    def verify(self, msg):
        c = self.c
        return d.document(h.receive("IBM", msg, c.f.stage,c.fleet,{d.UNITS["IBM"]:{}},[],c.custody,
                                    b"fixture",**self.options,recheck=True))

    def install(self, msg):
        self.calls.append(msg)
        self.assertEqual(msg,self.path.read_bytes())
        return dict(intentSha256=sha256(msg).hexdigest(), inboxInstalled=True, submissionConfirmed=False,
                    acceptanceConfirmed=False, resendAuthorized=False)

    def send(self, install=None):
        return delivery.deliver(*self.args,**self.options,verify=self.verify,install=install or self.install)

    def receipt(self):
        item = self.c.f.native_intent()
        cp = self.c.record["candidateReview"]["point"]
        item["enrollment"].update(parent=cp["block"],reviewedParent=cp["parent"])
        wire = dict(self.c.f.envelope,pinned_block=cp["block"],source_parent=cp["parent"])
        item["packetBlake2b"] = d.blake2b(d.canonical(wire)).hexdigest()
        return item

    def test_uncertain_attempt_cannot_retry(self):
        def lost(msg):
            self.install(msg)
            raise TimeoutError()
        self.assertRaises(TimeoutError,self.send,lost)
        self.assertRaisesRegex(ValueError,"already attempted",self.send)
        self.assertEqual(len(self.calls),1)
        self.assertFalse(d.PACKET.parent.exists())

    def test_stale_before_attempt(self):
        self.c.row["result"]["selectedDaa"] += 1
        self.assertRaisesRegex(ValueError,"issuer chain changed",self.send)
        self.assertFalse(self.path.exists() or self.calls)

    def test_partial_journal_blocks(self):
        self.path.touch()
        self.assertRaisesRegex(ValueError,"already attempted",self.send)
        self.assertFalse(self.calls)

    def test_native_mismatch(self):
        self.send()
        intent = d.read_record(self.path)
        for field in ("transactionIds","transactionHashes","feeInputs"):
            item = self.receipt()
            item["enrollment"][field].reverse()
            raw = d.canonical(item)
            self.assertRaisesRegex(ValueError,"different recovery",delivery.native,intent,raw,sha256(raw).hexdigest())
        for field in ("packetBlake2b","importEpoch"):
            item = self.receipt()
            item[field] = "ab"*64 if field=="packetBlake2b" else 2
            raw = d.canonical(item)
            self.assertRaises(ValueError,delivery.native,intent,raw,sha256(raw).hexdigest())

    def test_four_node_receipt(self):
        self.assertFalse(self.send()["acceptanceConfirmed"])
        item = self.receipt()
        raw = d.canonical(item)
        pin = sha256(raw).hexdigest()
        proof = dict(intentSha256=pin,feeInputsAbsent=True,virtualDaa=32008)
        report = dict(matchingPeers=4,before=dict(nodes=[dict(virtualDaa=32008)]*4),
                      history=dict(phase="registered",registrationBlock=item["child"],pair=dict(submission=proof)))
        def collect():
            return delivery.accepted(*self.args,**self.options,receipt=raw,receipt_pin=pin,channels={},identity={},models=[])
        with patch.object(fleet,"collect",return_value=report) as read:
            self.assertEqual(collect(),report)
            self.assertEqual(read.call_args.kwargs["submission"],dict(item,sha256=pin))
            for obj,key,val in ((report,"matchingPeers",3),(proof,"virtualDaa",32009),
                                (proof,"feeInputsAbsent",False),(report["history"],"registrationBlock","76"*64)):
                with patch.dict(obj,{key:val}):
                    self.assertRaisesRegex(ValueError,"uncertain recovery",collect)
        self.assertEqual(len(self.calls),1)
