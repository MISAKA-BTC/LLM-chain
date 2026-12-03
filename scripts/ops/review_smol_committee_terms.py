"""Compare the first testnet-12 service-bond CLI review with the adopted terms."""
import argparse
import hashlib
import json
from pathlib import Path

from smol_admission_carriers import SERVICE_MANIFEST, TESTNET12_GENESIS, require


def verify_review(cut, manifest_bytes, review):
    require(type(cut) is int and 0 <= cut < 2**64 - 4160, 'invalid activation DAA')
    require(hashlib.sha256(manifest_bytes).hexdigest() == SERVICE_MANIFEST, 'wrong seat manifest')
    manifest = json.loads(manifest_bytes)
    terms = bytes.fromhex(manifest['mad2TermsHex'])
    plan = bytes.fromhex(manifest['planId'])
    until = cut + 4096
    principal = 20_165_333_013
    require(review.get('serviceBondSompi') == principal and review.get('serviceUntilExclusive') == until
            and review.get('evidenceWindowDaa') == 64 and review.get('admissionPlan') == plan.hex(),
            'review differs from the adopted principal, service term, evidence window or plan')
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
                + principal.to_bytes(8, 'big') + until.to_bytes(8, 'big') + (64).to_bytes(8, 'big'))
        expected.append(dict(slot=slot, bond=bond, message=hashlib.sha3_512(body).hexdigest()))
    require(review.get('seats') == expected, 'seat order, bond or consent digest differs from the adopted contract')
    return dict(activationDaa=cut, releaseEligibleDaa=until + 64, reviewedSeats=len(expected))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--activation-daa', required=True, type=int)
    parser.add_argument('--manifest', required=True, type=Path)
    parser.add_argument('--review', required=True, type=Path, help='JSON from mining review-mad2-service-bonds')
    args = parser.parse_args()
    print(json.dumps(verify_review(args.activation_daa, args.manifest.read_bytes(), json.loads(args.review.read_bytes()))))
