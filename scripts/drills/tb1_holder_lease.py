"""Inspect a testnet-12 holder lease and prepare its detached bond-owner signature request."""
import argparse
import hashlib
import json
from pathlib import Path
import struct

from tb1_recovery_request import GENESIS, digest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('terms', type=Path, help='canonical Borsh lease (2500 bytes)')
    parser.add_argument('--ruleset', required=True)
    parser.add_argument('--channel-public-keys', nargs=3, type=Path, metavar=('EXEC', 'PANEL', 'ROLE'),
                        help='verify the three raw ML-DSA-65 public communication keys against this lease')
    parser.add_argument('--signature', type=Path, help='detached ML-DSA-87 bond-owner signature')
    parser.add_argument('--carrier-out', type=Path, help='assemble registration payload in a new file')
    args = parser.parse_args()
    if bool(args.signature) != bool(args.carrier_out):
        parser.error('--signature and --carrier-out must be supplied together')
    body = args.terms.read_bytes()
    if len(body) != 2500:
        parser.error('expected 2500-byte holder lease')
    index, lot = struct.unpack_from('<IQ', body, 64)
    amount, start, end = struct.unpack_from('<QQQ', body, 2476)
    owner, holder = body[76:140], body[140:2092]
    keys = [body[i:i + 64] for i in range(2092, 2284, 64)]
    if args.channel_public_keys:
        for path, expected in zip(args.channel_public_keys, keys):
            with path.open('rb') as stream:
                public = stream.read(1953)
            if (len(public) != 1952 or not any(public)
                    or hashlib.sha3_512(b'MISAKA/TB1/testnet12/holder-channel-key/v1' + public).digest() != expected):
                parser.error(f'communication key differs from lease: {path}')
    reservations = [body[i:i + 64] for i in range(2284, 2476, 64)]
    if (not lot or not amount or start >= end or not any(holder)
            or any(not all(any(v) for v in group) or len(set(group)) != 3 for group in (keys, reservations))):
        parser.error('invalid lease terms')
    message = bytes.fromhex(GENESIS) + digest(args.ruleset, 32) + body
    lease = hashlib.sha3_512(b'MISAKA/TB1/testnet12/holder-lease/v1' + body).hexdigest()
    if args.signature:
        signature = args.signature.read_bytes()
        if len(signature) != 4627:
            parser.error('invalid ML-DSA-87 signature length')
        with args.carrier_out.open('xb') as out:
            out.write(b'TB1LSE01' + body + signature)
    print(json.dumps(dict(lease=lease, fundingTransaction=body[:64].hex(), fundingIndex=index,
                          lot=lot, owner=owner.hex(), amountSompi=amount, fromDaa=start, untilExclusiveDaa=end,
                          holderKeySha3_512=hashlib.sha3_512(holder).hexdigest(),
                          communicationKeys=[k.hex() for k in keys], controlReservations=[r.hex() for r in reservations],
                          ownerSignatureContext='MISAKA/TB1/testnet12/holder-lease-owner/v1',
                          ownerSignatureMessageHex=message.hex(), expiredUnusedPayloadHex=(b'TB1LEND1' + bytes.fromhex(lease)).hex()), indent=2))


if __name__ == '__main__':
    main()
