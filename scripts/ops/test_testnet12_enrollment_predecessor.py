from unittest import TestCase, skipUnless
from copy import deepcopy
from hashlib import sha256

import test_testnet12_enrollment_delivery as fixture
import testnet12_enrollment_predecessor as source

d = source.d


@skipUnless(fixture.fixture.setup.fixture.owners.MLDSA87PrivateKey, "requires isolated ML-DSA-87")
class Predecessor(TestCase):
    def setUp(self):
        case = fixture.Delivery()
        self.addCleanup(case.doCleanups)
        case.setUp()
        case.send()
        c = case.c
        req = d.read_record(c.f.db.with_name(c.f.db.name+"."+source.h.JOURNAL))
        receipt = case.receipt()
        raw = d.canonical(receipt)
        self.db, self.packet = c.f.db, c.f.packet
        self.args = [c.f.envelope, req, d.read_record(case.path), raw, sha256(raw).hexdigest()]
        self.opts = dict(issuer=c.fleet[d.UNITS["IBM"]], marker=c.f.packet["rosterMarker"],
                         child=receipt["child"], signed_hashes=receipt["enrollment"]["transactionHashes"])

    def test_route_only(self):
        old = deepcopy(self.args[0])
        wire, record = source.predecessor(*self.args, **self.opts)
        self.assertEqual(old, self.args[0])
        self.assertNotEqual(wire["pinned_block"], old["pinned_block"])
        self.assertEqual(wire["transactions"], old["transactions"])
        self.assertEqual(record["child"], self.opts["child"])

    def test_mismatches(self):
        for name, value in (("child", "0"*128), ("marker", "1"*128),
                            ("signed_hashes", self.opts["signed_hashes"][::-1])):
            with self.subTest(name=name), self.assertRaises(ValueError):
                source.predecessor(*self.args, **dict(self.opts, **{name:value}))
        for index in range(3):
            args = deepcopy(self.args)
            if index == 0:
                args[0]["transactions"].reverse()
            elif index == 1:
                args[1]["point"]["parent"] = "3"*128
            else:
                args[2]["resendAuthorized"] = True
            with self.assertRaises(ValueError):
                source.predecessor(*args, **self.opts)

    def test_controller_requires_acceptance(self):
        _, req, intent, raw, pin = self.args
        terms = intent["enrollment"]
        tx, consent = terms["transactionIds"]
        enrollment = self.packet
        point = dict(services={d.UNITS["IBM"]:self.opts["issuer"]},
                     registration=self.opts["child"], virtual=123)
        proof = dict(feeInputsAbsent=True, resendAuthorized=False, virtualDaa=123, intentSha256=pin)
        pair = dict(submission=proof, matchedSeats=4, ownerSignaturesIndependentlyVerified=True,
                    enrollmentId=tx, consentId=consent, transactionHashes=terms["transactionHashes"])
        history = dict(pair=pair, phase="registered", registrationBlock=point["registration"],
                       serviceEnd=req["deadlineExclusive"], stageId=req["stageId"])
        live = dict(history=history, matchingPeers=4, matchedServices=4)
        db = self.db
        path = db.with_name(db.name+".first-native.json")
        with path.open("xb") as f:
            f.write(raw)
        path.chmod(0o600)
        wire, record = source.controller(db,live,point,enrollment)
        self.assertEqual(wire["pinned_block"],terms["parent"])
        self.assertEqual(record["child"],point["registration"])
        with self.assertRaises(ValueError):
            source.controller(db,dict(live,matchedServices=3),point,enrollment)
