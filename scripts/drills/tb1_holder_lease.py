"""Inspect a retained testnet-12 dedicated-holder lease and its original obligations."""
import argparse
import hashlib
import json
from pathlib import Path
import struct

from tb1_recovery_request import GENESIS, digest


def channel_commitment(path):
    with path.open('rb') as stream:
        key = stream.read(1953)
    if len(key) != 1952 or not any(key):
        raise ValueError(f'invalid ML-DSA-65 public communication key: {path}')
    return hashlib.sha3_512(b'MISAKA/TB1/testnet12/holder-channel-key/v1' + key).digest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('terms', type=Path, help='archived 2500-byte Borsh lease')
    parser.add_argument('--ruleset', required=True)
    parser.add_argument('--channel-public-keys', nargs=3, type=Path, metavar=('EXEC', 'PANEL', 'ROLE'),
                        help='verify the three raw ML-DSA-65 public communication keys against this lease')
    args = parser.parse_args()
    body = args.terms.read_bytes()
    if len(body) != 2500:
        parser.error('expected 2500-byte holder lease')
    index, lot = struct.unpack_from('<IQ', body, 64)
    amount, start, end = struct.unpack_from('<QQQ', body, 2476)
    owner, holder = body[76:140], body[140:2092]
    keys = [body[i:i + 64] for i in range(2092, 2284, 64)]
    if args.channel_public_keys:
        for path, expected in zip(args.channel_public_keys, keys):
            if channel_commitment(path) != expected:
                parser.error(f'communication key differs from lease: {path}')
    reservations = [body[i:i + 64] for i in range(2284, 2476, 64)]
    if (not lot or not amount or start >= end or not any(holder)
            or any(not all(any(v) for v in group) or len(set(group)) != 3 for group in (keys, reservations))):
        parser.error('invalid lease terms')
    message = bytes.fromhex(GENESIS) + digest(args.ruleset, 32) + body
    lease = hashlib.sha3_512(b'MISAKA/TB1/testnet12/holder-lease/v1' + body).hexdigest()
    print(json.dumps(dict(lease=lease, fundingTransaction=body[:64].hex(), fundingIndex=index,
                          lot=lot, owner=owner.hex(), amountSompi=amount, fromDaa=start, untilExclusiveDaa=end,
                          holderKeySha3_512=hashlib.sha3_512(holder).hexdigest(),
                          communicationKeys=[k.hex() for k in keys], controlReservations=[r.hex() for r in reservations],
                          ownerSignatureContext='MISAKA/TB1/testnet12/holder-lease-owner/v1',
                          ownerSignatureMessageHex=message.hex(), expiredUnusedPayloadHex=(b'TB1LEND1' + bytes.fromhex(lease)).hex()), indent=2))


if __name__ == '__main__':
    main()
