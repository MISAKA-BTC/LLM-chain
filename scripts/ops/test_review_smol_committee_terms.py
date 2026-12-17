import hashlib
import json
from pathlib import Path
import struct
import unittest

from review_smol_committee_terms import TESTNET12_GENESIS, initial_profile, verify_review


MAX_DAA = (1 << 64) - 1
MANIFEST = Path(__file__).resolve().parents[2] / 'docs/evidence/palw/testnet12-mad2-service-seats-public.json'


def service_review(raw, cut):
    """Reconstruct the four public messages without signatures or node access."""
    doc = json.loads(raw)
    terms = bytes.fromhex(doc['mad2TermsHex'])
    network = doc['network'].encode()
    domain = hashlib.blake2b(struct.pack('<Q', len(network)) + network + bytes.fromhex(TESTNET12_GENESIS),
                             key=b'misaka-palw/attempt-v2/network-domain/v1').digest()
    marker = hashlib.sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/authority/v1' + domain + terms[72:]).digest()
    seats = []
    for slot, member in enumerate(doc['serviceSeats']):
        bond = member['bond']
        start = 84 + slot * 2592
        digest = hashlib.sha3_512(b'MISAKA/model-service-bond/consent/v1')
        digest.update(domain + bytes.fromhex(doc['planId']) + marker + struct.pack('>Q', slot))
        digest.update(terms[start:start + 2592] + bytes.fromhex(member['stopKeyHex'] + member['resumeKeyHex']))
        digest.update(bytes.fromhex(bond['transactionId']) + struct.pack('<I', bond['index']))
        digest.update(struct.pack('>QQQ', 20_165_333_013, cut + 4096, 64))
        seats.append(dict(slot=slot, bond=bond, message=digest.hexdigest()))
    return dict(serviceBondSompi=20_165_333_013, serviceUntilExclusive=cut + 4096,
                evidenceWindowDaa=64, admissionPlan=doc['planId'], seats=seats)


class CommitteeTermsTests(unittest.TestCase):
    def test_original_and_last_finite_review_keep_the_digest_only_result(self):
        raw = MANIFEST.read_bytes()
        for cut in (24_618, MAX_DAA - 4161):
            with self.subTest(cut=cut):
                review = service_review(raw, cut)
                self.assertEqual(verify_review(cut, raw, review),
                                 dict(activationDaa=cut, releaseEligibleDaa=cut + 4160, reviewedSeats=4))
                review['seats'][0]['message'] = review['seats'][1]['message']
                with self.assertRaisesRegex(ValueError, 'consent digest'):
                    verify_review(cut, raw, review)

    def test_review_rejects_reserved_release_daa_and_overflow(self):
        raw = MANIFEST.read_bytes()
        for cut in (MAX_DAA - 4160, MAX_DAA - 4159):
            with self.subTest(cut=cut), self.assertRaisesRegex(ValueError, 'invalid activation DAA'):
                verify_review(cut, raw, service_review(raw, cut))

    def test_legacy_profile_generation_keeps_its_existing_bound(self):
        profile = initial_profile(MAX_DAA - 4160, MANIFEST.read_bytes(), False)
        self.assertEqual(profile['service_until_exclusive'], MAX_DAA - 64)
        self.assertIs(profile['service_grant'], False)
