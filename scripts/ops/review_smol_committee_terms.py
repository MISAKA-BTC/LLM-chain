"""Compare the first testnet-12 service-bond CLI review with the adopted terms.

The legacy review contains consent digests and terms for the supplied DAA.
It cannot establish FirstEnrollmentV1 activation or enrollment eligibility
on the selected branch. The release DAA assumes no unresolved cases.
"""
import argparse
import hashlib
import json
from pathlib import Path

from smol_admission_carriers import SERVICE_MANIFEST, TESTNET12_GENESIS, require


SERVICE_DURATION = 4096
EVIDENCE_WINDOW = 64
SEAT_PRINCIPAL = 20_165_333_013


def read_manifest(cut, manifest_bytes):
    require(type(cut) is int and 0 <= cut < 2**64 - SERVICE_DURATION - EVIDENCE_WINDOW, 'invalid activation DAA')
    require(hashlib.sha256(manifest_bytes).hexdigest() == SERVICE_MANIFEST, 'wrong seat manifest')
    return json.loads(manifest_bytes)


def initial_profile(cut, manifest_bytes, service_grant):
    manifest = read_manifest(cut, manifest_bytes)
    require(cut > 22_850, 'activation must follow the testnet-12 full protocol fence')
    terms = bytes.fromhex(manifest['mad2TermsHex'])
    seats = manifest['serviceSeats']

    def assignment(key):
        digest = hashlib.sha3_512(b'MISAKA/private/MODEL_SAFETY/assignment/v1')
        digest.update(terms[72:84])  # ordered epoch (u64 BE) and fault budget (u32 BE)
        for seat in seats:
            digest.update(bytes.fromhex(seat[key]))
        return digest.hexdigest()

    return dict(activation_daa=cut, full_protocol_daa=22_850, admission_plan=manifest['planId'],
                policy_id=terms[:64].hex(), safety_assignment=assignment('stopKeyHex'),
                resume_assignment=assignment('resumeKeyHex'), pause_sompi=0, resume_sompi=0,
                service_until_exclusive=cut + SERVICE_DURATION, evidence_window_daa=EVIDENCE_WINDOW,
                service_bond_sompi=SEAT_PRINCIPAL, max_retirement_review_daa=64, registered_hex64=True,
                service_grant=service_grant, retirement_review_grant=True, retirement_grant=True)


def consent_messages(cut, manifest_bytes):
    manifest = read_manifest(cut, manifest_bytes)
    # FirstEnrollmentV1::validate also excludes the u64::MAX sentinel.
    require(cut + SERVICE_DURATION + EVIDENCE_WINDOW < 2**64 - 1,
            'invalid activation DAA for FirstEnrollmentV1')
    terms = bytes.fromhex(manifest['mad2TermsHex'])
    plan = bytes.fromhex(manifest['planId'])
    until = cut + SERVICE_DURATION
    name = b'testnet-12'
    network = hashlib.blake2b(len(name).to_bytes(8, 'little') + name + bytes.fromhex(TESTNET12_GENESIS),
                              key=b'misaka-palw/attempt-v2/network-domain/v1').digest()
    marker = hashlib.sha3_512(b'MISAKA/private/MAD2/MODEL_ADMISSION/authority/v1' + network + terms[72:]).digest()
    expected = []
    for slot, row in enumerate(manifest['serviceSeats']):
        bond = row['bond']
        outpoint = bytes.fromhex(bond['transactionId']) + bond['index'].to_bytes(4, 'little')
        ballot_key = terms[84 + slot * 2592:84 + (slot + 1) * 2592]
        body = (b'MISAKA/model-service-bond/consent/v1' + network + plan + marker + slot.to_bytes(8, 'big')
                + ballot_key + bytes.fromhex(row['stopKeyHex']) + bytes.fromhex(row['resumeKeyHex']) + outpoint
                + SEAT_PRINCIPAL.to_bytes(8, 'big') + until.to_bytes(8, 'big') + EVIDENCE_WINDOW.to_bytes(8, 'big'))
        expected.append(dict(slot=slot, bond=bond, message=hashlib.sha3_512(body).hexdigest()))
    return expected


def verify_review(cut, manifest_bytes, review):
    expected = consent_messages(cut, manifest_bytes)
    plan = bytes.fromhex(read_manifest(cut, manifest_bytes)['planId'])
    until = cut + SERVICE_DURATION
    require(isinstance(review, dict) and all(type(review.get(field)) is int for field in
            ('serviceBondSompi', 'serviceUntilExclusive', 'evidenceWindowDaa')), 'expected integer service terms')
    require(review.get('serviceBondSompi') == SEAT_PRINCIPAL and review.get('serviceUntilExclusive') == until
            and review.get('evidenceWindowDaa') == EVIDENCE_WINDOW and review.get('admissionPlan') == plan.hex(),
            'review differs from the adopted principal, service term, evidence window or plan')
    # JSON booleans and floats compare equal to some integer slots in Python.
    require(json.dumps(review.get('seats'), sort_keys=True) == json.dumps(expected, sort_keys=True),
            'seat order, bond or consent digest differs from the adopted contract')
    return dict(activationDaa=cut, releaseEligibleDaa=until + EVIDENCE_WINDOW, reviewedSeats=len(expected))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--activation-daa', required=True, type=int)
    parser.add_argument('--manifest', required=True, type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument('--review', type=Path, help='JSON from mining review-mad2-service-bonds')
    mode.add_argument('--profile-service-grant', choices=['granted', 'withheld'],
                      help='emit the legacy offline ModelGovernanceProfile candidate with this service-plan permission')
    args = parser.parse_args()
    manifest_bytes = args.manifest.read_bytes()
    if args.review:
        result = verify_review(args.activation_daa, manifest_bytes, json.loads(args.review.read_bytes()))
    else:
        result = initial_profile(args.activation_daa, manifest_bytes, args.profile_service_grant == 'granted')
    print(json.dumps(result))
