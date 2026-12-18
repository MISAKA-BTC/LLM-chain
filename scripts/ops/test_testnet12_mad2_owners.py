"""No live material. Every test signature uses fresh keys and an isolated genesis."""
from copy import deepcopy
from hashlib import sha3_512
from unittest import TestCase, skipUnless
from unittest.mock import patch

import review_smol_committee_terms as terms
import testnet12_mad2_owners as op
from testnet12_mad2_consent import CONTEXT
import test_testnet12_mad2_receipt as receipt
try:
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PrivateKey
except ImportError:
    MLDSA87PrivateKey = None


@skipUnless(MLDSA87PrivateKey, "requires cryptography with ML-DSA-87")
class Owners(TestCase):
    def setUp(self):
        f = receipt.RegistrationReceipt()
        f.setUp()
        self.stage = f.stage
        self.enterContext(patch.object(terms, "TESTNET12_GENESIS", sha3_512(b"isolated signer route").hexdigest()))
        self.enterContext(patch.object(op, "compare"))
        self.keys = [MLDSA87PrivateKey.generate() for _ in range(4)]
        self.public = [k.public_key().public_bytes_raw() for k in self.keys]
        self.calls = []
        self.review = dict(serviceBondSompi=terms.SEAT_PRINCIPAL, serviceUntilExclusive=36096,
                           evidenceWindowDaa=64, admissionPlan=f.stage["admission_plan"],
                           seats=terms.consent_messages(32000, op.SERVICE_SEATS.read_bytes()))
        cut = dict(nodes=[dict(virtualDaa=32002, sink=f.child["block"], importEpoch=1,
                               peer=h) for h in op.HOSTS], checkpoint=dict(f.child, parentDaa=f.parent["daa"]))
        self.live = dict(matchingPeers=4, matchedServices=4, before=cut, after=deepcopy(cut),
                         currentAuthority=None, serviceObservations={
                             h: dict(activationDaa=32000, service=dict(peer=h)) for h in op.HOSTS},
                         crossing=dict(f.parent, parent="01"*64, palwCommitment="02"*64),
                         parent=dict(f.parent, parent="01"*64, palwCommitment="02"*64),
                         history=dict(phase="boundary_only", counts=dict(op.gate.history_counts({}), boundary=1),
                                      stageId=sha3_512(op.DOMAIN + op.encoded(self.stage)).hexdigest()))

    def sign(self, host, tip, i, msg):
        self.calls.append((i, host))
        self.assertEqual(tip, "04"*64)
        signature = self.keys[i].sign(bytes.fromhex(msg), CONTEXT)
        return dict(slot=i, message=msg, signatureHex=signature.hex())

    def collect(self, **kwargs):
        return op.collect(self.stage, self.public, {}, observe=kwargs.get("observe", lambda: self.live),
                          review=kwargs.get("review", lambda host, tip: self.review), sign=kwargs.get("sign", self.sign))

    def test_order_and_host(self):
        self.assertEqual([row["slot"] for row in self.collect()], list(range(4)))
        self.assertEqual(sorted(self.calls), [(0, "IBM"), (1, "seat5"), (2, "seat7"), (3, "seat7")])

    def test_no_early_or_duplicate_requests(self):
        for phase in ("original", "awaiting_child_of_crossing", "registered"):
            self.live["history"]["phase"] = phase
            self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_wrong_contract_or_service(self):
        self.stage["prior_identity_id"] = "00"*32
        self.live["history"]["stageId"] = sha3_512(op.DOMAIN + op.encoded(self.stage)).hexdigest()
        self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_peer_replacement(self):
        self.live["serviceObservations"]["IBM"]["service"]["peer"] = "unexpected"
        self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_expired_candidate(self):
        for side in ("before", "after"):
            for node in self.live[side]["nodes"]:
                node["virtualDaa"] = 36096
        self.assertRaises(ValueError, self.collect)
        self.assertFalse(self.calls)

    def test_bad_fourth_review_stops_every_signature(self):
        self.assertRaises(ValueError, self.collect, review=lambda host, tip: dict(self.review, serviceBondSompi=0)
                          if host == "Host95" else self.review)
        self.assertFalse(self.calls)

    def test_changed_service_during_review_or_collection(self):
        moved = deepcopy(self.live)
        moved["serviceObservations"]["IBM"]["generation"] = "next"
        for n in (1, 2):
            snapshots = iter([self.live]*n + [moved])
            self.assertRaises(ValueError, self.collect, observe=lambda: next(snapshots))
            self.assertEqual(len(self.calls), 4 if n == 2 else 0)

    def test_bad_owner_signature(self):
        def sign(host, tip, i, msg):
            row = self.sign(host, tip, i, msg)
            return dict(row, signatureHex="00"*4627) if i == 2 else row
        self.assertRaisesRegex(ValueError, "wrong owner signature", self.collect, sign=sign)
