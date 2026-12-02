"""Encode the testnet-12 recovery statement for independent offline review.

All digests are canonical lowercase hex. Supply the stable native anchor and
the canonical public successor plan. No keys are needed.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct

GENESIS = 'a27f8f44fe4d91a5bed940be9dbd6d260ccb95cc00d948b1c08ddb6bd1a5f02542a6cf35c7a4d959ba4863ac1557861671763e5cc22937c697870283a8ca1f23'
PREDECESSOR = 'd352aa5b91b37314bc090e4eae41d2e40c346a1223af980df986cd4cb5d5b5fa7393f018c7b0e4d6c87b5c05a80accc16da30b84abe4f15c85b18924b0e0999f'
DOMAIN = 'MISAKA/TB1/testnet12/rebootstrap/v1'


def digest(value, size):
    raw = bytes.fromhex(value)
    if len(raw) != size or raw.hex() != value or not any(raw):
        raise ValueError(f'expected a nonzero {size}-byte lowercase hex digest')
    return raw


def statement(genesis, ruleset, anchor, successor, rounds, valid_from, deadline):
    if successor == PREDECESSOR or not 0 <= valid_from < deadline < 2**64:
        raise ValueError('invalid successor or exclusive DAA interval')
    return b''.join((digest(genesis, 64), digest(ruleset, 32), bytes.fromhex(PREDECESSOR),
                     struct.pack('<Q', 1), digest(anchor, 64), digest(successor, 64),
                     digest(rounds, 64), struct.pack('<QQ', valid_from, deadline)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('manifest', type=Path, help='published old committee manifest')
    for name in ('ruleset', 'anchor'):
        parser.add_argument('--' + name, required=True)
    parser.add_argument('--plan', type=Path, required=True, help='512-byte canonical successor plan')
    parser.add_argument('--roster', type=Path, required=True, help='four ordered lease digest and ML-DSA-65 key pairs')
    parser.add_argument('--holder-proofs', type=Path, help='four detached ML-DSA-65 signatures in seat order')
    parser.add_argument('--valid-from', type=int, required=True)
    parser.add_argument('--deadline', type=int, required=True)
    parser.add_argument('--signature', action='append', default=[], metavar='SEAT=FILE',
                        help='detached ML-DSA-87 signature for this statement, seats 0 through 3')
    parser.add_argument('--carrier-out', type=Path, help='assemble signed lifecycle payload in a new file')
    args = parser.parse_args()
    if bool(args.signature) != bool(args.carrier_out):
        parser.error('--signature and --carrier-out must be supplied together')
    manifest = json.loads(args.manifest.read_bytes())
    plan = bytes.fromhex(manifest['planBorshHex'])
    actual = hashlib.sha3_512(b'MISAKA/private/TB1/isolated-bootstrap/v1' + plan).hexdigest()
    if len(plan) != 10520 or actual != PREDECESSOR or manifest['planId'] != actual:
        parser.error('manifest differs from the testnet-12 recovery predecessor')
    successor_plan = args.plan.read_bytes()
    if len(successor_plan) != 512:
        parser.error('expected suite and roster roots, followed by EXEC, PANEL and ROLE rows')
    suite, roster = successor_plan[:64], successor_plan[64:128]
    rows = successor_plan[128:]
    if not any(suite) or not any(roster):
        parser.error('missing suite or roster')
    opening = args.roster.read_bytes()
    if len(opening) != 8064 or hashlib.sha3_512(b'MISAKA/TB1/testnet12/successor-roster/v1' + opening).digest() != roster:
        parser.error('successor roster opening differs from plan')
    leases, keys = [], []
    for offset in range(0, len(opening), 2016):
        lease, key = opening[offset:offset + 64], opening[offset + 64:offset + 2016]
        if not any(lease) or not any(key) or lease in leases or key in keys:
            parser.error('invalid or duplicate successor seat')
        leases.append(lease)
        keys.append(key)
    review = {}
    for index, purpose in enumerate(('EXEC', 'PANEL', 'ROLE')):
        blue_and_daa = struct.unpack_from('<8Q', rows, index * 128)
        policy = rows[index * 128 + 64:(index + 1) * 128]
        blue = blue_and_daa[:6]
        start, end = blue_and_daa[6:]
        if not any(policy) or any(a >= b for a, b in zip(blue, blue[1:])) or start >= end:
            parser.error(f'invalid {purpose} schedule')
        review[purpose] = dict(vssAndFreezeBlue=blue, releaseFromDaa=start,
                               deadlineExclusiveDaa=end, freezePolicy=policy.hex())
    if (review['EXEC']['vssAndFreezeBlue'][-1] >= review['PANEL']['vssAndFreezeBlue'][-1]
            or review['EXEC']['releaseFromDaa'] >= review['PANEL']['releaseFromDaa']):
        parser.error('PANEL must follow EXEC freeze and release opening')
    successor = hashlib.sha3_512(b'MISAKA/TB1/testnet12/successor/v1' + successor_plan).hexdigest()
    rounds = hashlib.sha3_512(b'MISAKA/TB1/testnet12/rounds/v1' + rows).hexdigest()
    body = statement(GENESIS, args.ruleset, args.anchor, successor, rounds,
                     args.valid_from, args.deadline)
    if args.carrier_out:
        if args.holder_proofs is None:
            parser.error('--carrier-out requires --holder-proofs')
        proofs = args.holder_proofs.read_bytes()
        if len(proofs) != 4 * 3309:
            parser.error('expected four detached ML-DSA-65 signatures')
        votes = {}
        for item in args.signature:
            seat, separator, path = item.partition('=')
            if not separator or seat not in ('0', '1', '2', '3') or seat in votes:
                parser.error('expected distinct seat numbers 0 through 3, as SEAT=FILE')
            signature = Path(path).read_bytes()
            if len(signature) != 4627:
                parser.error(f'invalid signature length for seat {seat}')
            votes[seat] = bytes([int(seat)]) + signature
        if len(votes) < 3:
            parser.error('at least three detached signatures are required')
        payload = b'TB1RCV01' + body + successor_plan + plan + opening + proofs + b''.join(votes[k] for k in sorted(votes))
        with args.carrier_out.open('xb') as output:
            output.write(payload)
    print(json.dumps(dict(context=DOMAIN, suite=suite.hex(), roster=roster.hex(),
                          successor=successor, roundsCommitment=rounds, rounds=review,
                          holderContext='MISAKA/TB1/testnet12/successor-holder/v1',
                          holders=[dict(slot=i, lease=lease.hex(), keySha3_512=hashlib.sha3_512(keys[i]).hexdigest(),
                                        messageHex=(body + bytes([i])).hex()) for i, lease in enumerate(leases)],
                          unsignedStatementHex=body.hex(),
                          sha3_512=hashlib.sha3_512(body).hexdigest()), indent=2))


if __name__ == '__main__':
    main()
