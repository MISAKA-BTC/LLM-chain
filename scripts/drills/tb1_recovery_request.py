"""Encode the testnet-12 recovery statement for independent offline review.

All digests are canonical lowercase hex. Supply the stable native anchor and
the commitments of the reviewed successor and its rounds. No keys are needed.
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
    for name in ('ruleset', 'anchor', 'successor', 'rounds'):
        parser.add_argument('--' + name, required=True)
    parser.add_argument('--valid-from', type=int, required=True)
    parser.add_argument('--deadline', type=int, required=True)
    args = parser.parse_args()
    manifest = json.loads(args.manifest.read_bytes())
    plan = bytes.fromhex(manifest['planBorshHex'])
    actual = hashlib.sha3_512(b'MISAKA/private/TB1/isolated-bootstrap/v1' + plan).hexdigest()
    if len(plan) != 10520 or actual != PREDECESSOR or manifest['planId'] != actual:
        parser.error('manifest differs from the testnet-12 recovery predecessor')
    body = statement(GENESIS, args.ruleset, args.anchor, args.successor, args.rounds,
                     args.valid_from, args.deadline)
    print(json.dumps(dict(context=DOMAIN, unsignedStatementHex=body.hex(),
                          sha3_512=hashlib.sha3_512(body).hexdigest()), indent=2))


if __name__ == '__main__':
    main()
