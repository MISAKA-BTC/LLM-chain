"""Review or assemble the one-time TB1RCV02 testnet-12 certificate offline.

The proposal JSON has ruleset, stableAnchor, validFromDaa, deadlineExclusiveDaa,
suite, seats, rounds, serviceFromDaa, serviceUntilExclusive, evidenceUntilExclusive,
exposureSompi and maxCandidates. Supply four operator-sorted seats, each with an
operator, transactionId and index. Each EXEC/PANEL/ROLE round specifies six
vssAndFreezeBlue cuts, releaseFromDaa, deadlineExclusiveDaa and freezePolicy.
Hashes use canonical lowercase hex. Sign the raw --body-out bytes with pure
ML-DSA-87 and the exact printed context. The published predecessor manifest
supplies verification keys. The program uses public data only.
"""
import argparse
import hashlib
import json
import struct
from pathlib import Path

from tb1_recovery_request import COMMON_RECOVERY_CONTEXT, GENESIS, PREDECESSOR, digest, verify_detached


def hash_bytes(domain, data):
    return hashlib.sha3_512(domain.encode('ascii') + data).digest()


def uint(value, bits=64):
    if type(value) is not int or not 0 <= value < 2**bits:
        raise ValueError(f'expected an unsigned {bits}-bit integer')
    return value


def fields(obj, names):
    if not isinstance(obj, dict) or set(obj) != set(names.split()):
        raise ValueError(f'expected exactly these fields: {names}')


def body_for(proposal, old_exec_release):
    fields(proposal, 'ruleset stableAnchor validFromDaa deadlineExclusiveDaa suite seats rounds serviceFromDaa '
           'serviceUntilExclusive evidenceUntilExclusive exposureSompi maxCandidates')
    start, end, service, until, evidence, exposure = (
        uint(proposal[name]) for name in ('validFromDaa', 'deadlineExclusiveDaa', 'serviceFromDaa',
                                          'serviceUntilExclusive', 'evidenceUntilExclusive', 'exposureSompi'))
    maximum = uint(proposal['maxCandidates'], 32)
    if not old_exec_release <= start < end <= service < until <= evidence or not exposure or maximum < 4:
        raise ValueError('invalid recovery, duty, evidence, exposure or candidate bounds')
    seats = proposal['seats']
    if not isinstance(seats, list) or len(seats) != 4:
        raise ValueError('expected four ordered common seats')
    operators, bonds = [], []
    encoded = bytearray()
    for seat in seats:
        fields(seat, 'operator transactionId index')
        operator = digest(seat['operator'], 64)
        bond = digest(seat['transactionId'], 64) + struct.pack('<I', uint(seat['index'], 32))
        operators.append(operator)
        bonds.append(bond)
        encoded.extend(operator + bond)
    if operators != sorted(set(operators)) or len(set(bonds)) != 4:
        raise ValueError('noncanonical operator order or repeated bond')
    roster = hash_bytes('MISAKA/TB1/common-duty/first-cohort/v2', encoded)
    suite = digest(proposal['suite'], 64)
    plan = bytearray(suite + roster)
    rounds = proposal['rounds']
    fields(rounds, 'EXEC PANEL ROLE')
    for purpose in ('EXEC', 'PANEL', 'ROLE'):
        row = rounds[purpose]
        fields(row, 'vssAndFreezeBlue releaseFromDaa deadlineExclusiveDaa freezePolicy')
        cuts = row['vssAndFreezeBlue']
        if not isinstance(cuts, list) or len(cuts) != 6 or [uint(x) for x in cuts] != sorted(set(cuts)):
            raise ValueError(f'invalid {purpose} blue coordinates')
        release, expiry = uint(row['releaseFromDaa']), uint(row['deadlineExclusiveDaa'])
        if not service < release < expiry <= until:
            raise ValueError(f'{purpose} release outside duty term')
        policy = digest(row['freezePolicy'], 64)
        if purpose == 'PANEL' and policy != hash_bytes('MISAKA/private/TB1/PANEL/stake-ticket/full-replay/v1', b'\0\0\0\1'):
            raise ValueError('PANEL must commit the one-seat G14 policy')
        plan.extend(struct.pack('<8Q', *cuts, release, expiry) + policy)
    ex, pa = rounds['EXEC'], rounds['PANEL']
    a, b = ex['vssAndFreezeBlue'], pa['vssAndFreezeBlue']
    if a[5] >= b[5] or ex['releaseFromDaa'] >= pa['releaseFromDaa'] or a[5] - max(a[4], b[4]) < 2:
        raise ValueError('EXEC/PANEL schedule lacks the required joint preparation interval')
    schedule = hash_bytes('MISAKA/TB1/common-duty/first-schedule/v2', plan)
    return (bytes.fromhex(GENESIS) + digest(proposal['ruleset'], 32) + bytes.fromhex(PREDECESSOR)
            + struct.pack('<Q', 1) + digest(proposal['stableAnchor'], 64) + struct.pack('<QQ', start, end)
            + plan + suite + schedule + struct.pack('<QQQQI', service, until, evidence, exposure, maximum) + encoded)


def review_packet(body, manifest, witness):
    if witness:
        raise ValueError("all-bond recovery requires an empty roster witness")
    if len(body) != 1452 or len(manifest) != 10520 or len(body) + len(manifest) + len(witness) > 65536:
        raise ValueError('invalid size for local node review')
    return body + manifest + witness


def assemble(body, manifest, votes, witness, approved, openssl):
    review_packet(body, manifest, witness)
    if hash_bytes(COMMON_RECOVERY_CONTEXT, body).hex() != approved:
        raise ValueError('assignment differs from independently reviewed digest')
    if not 3 <= len(votes) <= 4:
        raise ValueError('three or four distinct original authority signatures required')
    certificate = bytearray(b'TB1RCV02' + body + manifest + bytes([len(votes)]))
    for seat, signature in sorted(votes.items()):
        if seat not in range(4):
            raise ValueError('unknown original authority seat')
        offset = 64 + seat * 2592
        verify_detached(openssl, manifest[offset:offset + 2592], signature, body, COMMON_RECOVERY_CONTEXT)
        certificate.extend(bytes([seat]) + signature)
    return bytes(certificate) + witness


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('manifest', type=Path, help='original bootstrap manifest JSON')
    p.add_argument('proposal', type=Path)
    output = p.add_mutually_exclusive_group()
    output.add_argument('--body-out', type=Path, help='write the exact bytes to sign')
    output.add_argument('--review-out', type=Path, help='write the complete public packet for each local common-authorize signer')
    output.add_argument('--carrier-out', type=Path, help='write the verified signature bundle with its supplied witness')
    p.add_argument('--signature', action='append', default=[], metavar='ORIGINAL_SLOT=FILE')
    p.add_argument('--approved-assignment', help='assignment digest from independent review')
    p.add_argument('--validator-witness', type=Path, help='legacy option, accepts an empty file only')
    p.add_argument('--openssl', default='openssl')
    args = p.parse_args()
    try:
        public = json.loads(args.manifest.read_bytes())
        manifest = bytes.fromhex(public['planBorshHex'])
        if (len(manifest) != 10520 or public['planId'] != PREDECESSOR or
                hash_bytes('MISAKA/private/TB1/isolated-bootstrap/v1', manifest).hex() != PREDECESSOR):
            raise ValueError('manifest differs from the pinned original testnet-12 plan')
        proposal = json.loads(args.proposal.read_bytes())
        body = body_for(proposal, struct.unpack_from('<Q', manifest, 64 + 4 * 2592 + 6 * 8)[0])
        assignment = hash_bytes(COMMON_RECOVERY_CONTEXT, body).hex()
        if args.carrier_out:
            if not args.approved_assignment:
                raise ValueError('assembly requires --approved-assignment')
            votes = {}
            for item in args.signature:
                slot, sep, filename = item.partition('=')
                if not sep or slot not in ('0', '1', '2', '3') or int(slot) in votes:
                    raise ValueError('expected distinct original seats 0..3 as SLOT=FILE')
                votes[int(slot)] = Path(filename).read_bytes()
            carrier = assemble(body, manifest, votes, (args.validator_witness.read_bytes() if args.validator_witness else b''), args.approved_assignment, args.openssl)
            with args.carrier_out.open('xb') as dst:
                dst.write(carrier)
        elif args.review_out:
            if args.signature or args.approved_assignment:
                raise ValueError('review requires an unsigned proposal')
            packet = review_packet(body, manifest, (args.validator_witness.read_bytes() if args.validator_witness else b''))
            with args.review_out.open('xb') as dst:
                dst.write(packet)
        elif args.signature or args.approved_assignment or args.validator_witness:
            raise ValueError('signature assembly options require --carrier-out')
        elif args.body_out:
            with args.body_out.open('xb') as dst:
                dst.write(body)
        print(json.dumps(dict(proposal=proposal, genesis=GENESIS, predecessor=PREDECESSOR, generation=1,
                              context=COMMON_RECOVERY_CONTEXT, assignment=assignment, bodyBytes=len(body),
                              roster=body[312:376].hex(), schedule=body[824:888].hex(),
                              chainChecksPending=['activation and predecessor state', 'anchor stability',
                                                 'inclusion DAA and blue', 'funded bond eligibility and duty capacity']),
                         indent=2))
    except (ValueError, KeyError, OSError, TypeError) as error:
        p.error(str(error))


if __name__ == '__main__':
    main()
