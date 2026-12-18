"""Synthetic accounting and isolated in-memory keys. Never sign a public network message."""
from hashlib import sha3_512
import struct
import unittest
from unittest.mock import Mock, patch

import review_smol_committee_terms as terms
import testnet12_mad2_consent as consent
import testnet12_mad2_follow as follow
import test_testnet12_mad2_receipt as receipts

try:
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PrivateKey
except ImportError:
    MLDSA87PrivateKey = None


class CommitteeAudit(unittest.TestCase):
    def setUp(self):
        self.f = receipts.RegistrationReceipt()
        self.f.setUp()
        self.block = bytes.fromhex(self.f.parent["block"])
        self.raw = follow.SERVICE_SEATS.read_bytes()
        self.seats = terms.read_manifest(32000, self.raw)["serviceSeats"]
        self.operators = [(bytes([i+1])*64).hex() for i in range(4)]
        self.stage_id = sha3_512(follow.DOMAIN+follow.encoded(self.f.stage)).hexdigest()
        self.rows = self.f.rows
        amount = terms.SEAT_PRINCIPAL
        for seat, op in zip(self.seats, self.operators):
            bond = consent.outpoint(seat)
            key = bond[:64] + bond[64:][::-1]
            owner = bytes.fromhex(op)
            self.rows[b"F"+key] = bond + owner + struct.pack("<QQ", amount, 1)
            self.rows[b"TB1/held/"+key] = struct.pack("<Q", amount+11)
            self.rows[b"K\x07"+self.block+key] = bond + struct.pack("<Q", 1)
            self.rows[b"L"+key+struct.pack(">Q", 1)] = (bond + owner + struct.pack("<Q", 1) + self.block
                                                      + struct.pack("<BQBBQ", 5, amount, 0, 1, 0))

    def check_lots(self):
        return consent.check_lots(self.rows, self.block, self.seats, self.operators)

    def test_service_lots_are_actually_held(self):
        self.assertEqual(self.check_lots(), [1]*4)
        for prefix in (b"F", b"L", b"K\x07", b"TB1/held/"):
            keys = [k for k in self.rows if k.startswith(prefix)]
            self.assertEqual(len(keys), 4)
            for key in keys:
                with patch.dict(self.rows), self.assertRaises(ValueError):
                    del self.rows[key]
                    self.check_lots()

    def test_lot_belongs_to_this_committee_only(self):
        lot = next(k for k in self.rows if k.startswith(b"L"))
        for at in [68, 132, 140, 204, 205, 213, 214, 215]:
            value = bytearray(self.rows[lot])
            value[at] ^= 1
            with self.subTest(at=at), patch.dict(self.rows, {lot:bytes(value)}), self.assertRaises(ValueError):
                self.check_lots()
        held = next(k for k in self.rows if k.startswith(b"TB1/held/"))
        with patch.dict(self.rows, {held:struct.pack("<Q", terms.SEAT_PRINCIPAL-1)}), self.assertRaises(ValueError):
            self.check_lots()

    def test_same_term_different_parent_requires_a_separate_boundary_pin(self):
        changed = dict(self.f.stage, adoption_anchor=dict(self.f.stage["adoption_anchor"], block="33"*64))
        with self.assertRaisesRegex(ValueError, "wrong owner review boundary"):
            follow.collect([], {}, changed, [], owner_stage_id=self.stage_id)
        with self.assertRaisesRegex(ValueError, "wrong owner review boundary"):
            follow.collect([], {}, None, [], owner_stage_id=self.stage_id)

    @unittest.skipUnless(MLDSA87PrivateKey, "requires cryptography with ML-DSA-87")
    def test_isolated_keys_reject_changed_terms_and_cross_network_reuse(self):
        context = b"isolated-mad2-owner-regression"
        isolated = sha3_512(context).hexdigest()
        self.assertNotEqual(isolated, terms.TESTNET12_GENESIS)
        public = terms.consent_messages(32000, self.raw)
        with patch.object(terms, "TESTNET12_GENESIS", isolated):
            messages = terms.consent_messages(32000, self.raw)
            self.assertTrue(all(x["message"] != y["message"] for x,y in zip(messages, public)))
            private = [MLDSA87PrivateKey.generate() for _ in range(4)]
            keys = [k.public_key().public_bytes_raw() for k in private]
            opening = bytearray(self.rows[self.f.key])
            stride = 68+2*2592+4627
            for index, (key, msg) in enumerate(zip(private, messages)):
                end = self.f.offset+(index+1)*stride
                opening[end-4627:end] = key.sign(bytes.fromhex(msg["message"]), consent.CONTEXT)
            data = bytes(opening[self.f.offset:])
            consent.check_signatures(keys, messages, data)
            with patch.object(terms, "SEAT_PRINCIPAL", terms.SEAT_PRINCIPAL+1):
                higher = terms.consent_messages(32000, self.raw)
            with patch.object(terms, "EVIDENCE_WINDOW", 65):
                later = terms.consent_messages(32000, self.raw)
            for changed in [public, higher, later, terms.consent_messages(32001, self.raw)]:
                with self.assertRaisesRegex(ValueError, "wrong owner signature"):
                    consent.check_signatures(keys, changed, data)
            for i in range(4):
                broken = bytearray(data)
                broken[(i+1)*stride-1] ^= 1
                with self.assertRaisesRegex(ValueError, f"wrong owner signature at slot {i}"):
                    consent.check_signatures(keys, messages, bytes(broken))
            with self.assertRaisesRegex(ValueError, "wrong owner signature"):
                consent.check_signatures(keys[::-1], messages, data)
            self.rows[self.f.key] = self.f.latest[self.f.key] = bytes(opening)
            self.f.txs[1]["payload"] = (b"MAD2BD01"+data).hex()
            self.f.refresh_commitments()
            peer = Mock()
            peer.call.side_effect = [self.f.path, dict(block=self.f.body)]
            with patch.object(follow, "selected", return_value=self.f.child), \
                 patch.object(follow, "read_committed_court_rows", return_value=self.rows), \
                 patch.object(consent, "read_owners", return_value=("34"*64, keys, self.operators)):
                r = follow.registration_evidence(peer, self.f.parent, self.f.latest, self.f.stage, self.f.child,
                                                 owner_stage_id=self.stage_id)
            self.assertTrue(r["ownerSignaturesIndependentlyVerified"])
            self.assertEqual(r["originalServiceLotIndexes"], [1]*4)
            self.assertFalse(r["historicalFundingReplayProven"])
