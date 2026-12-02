"""Prepare a testnet-12 holder lease for its detached bond-owner signature.

For --encode-terms-out, provide JSON with fundingTransaction, fundingIndex, lot,
owner, holderPublicKey, channelPublicKeys, controlReservations, amountSompi,
fromDaa and untilExclusiveDaa. Public key paths are relative to the JSON file.
channelPublicKeys and controlReservations are objects keyed by EXEC, PANEL and
ROLE. Supply the actual reservation IDs as lowercase hex. Registering a lease
binds those IDs and collateral; capacity is verified separately at preparation.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct

from tb1_recovery_request import GENESIS, digest


PURPOSES = ('EXEC', 'PANEL', 'ROLE')


def channel_commitment(path):
    with path.open('rb') as stream:
        key = stream.read(1953)
    if len(key) != 1952 or not any(key):
        raise ValueError(f'invalid ML-DSA-65 public communication key: {path}')
    return hashlib.sha3_512(b'MISAKA/TB1/testnet12/holder-channel-key/v1' + key).digest()


def encode_terms(path):
    """Read public operator inputs and serialize the native HolderLease field order."""
    data = json.loads(path.read_text())
    fields = {'fundingTransaction', 'fundingIndex', 'lot', 'owner', 'holderPublicKey',
              'channelPublicKeys', 'controlReservations', 'amountSompi', 'fromDaa', 'untilExclusiveDaa'}
    if not isinstance(data, dict) or set(data) != fields:
        raise ValueError(f'expected exactly these lease fields: {sorted(fields)}')
    for name in ('channelPublicKeys', 'controlReservations'):
        if not isinstance(data[name], dict) or set(data[name]) != set(PURPOSES):
            raise ValueError(f'{name} must name EXEC, PANEL and ROLE')
    for name in ('fundingIndex', 'lot', 'amountSompi', 'fromDaa', 'untilExclusiveDaa'):
        bits = 32 if name == 'fundingIndex' else 64
        if type(data[name]) is not int or not 0 <= data[name] < 2**bits:
            raise ValueError(f'{name} must be an unsigned {bits}-bit integer')
    with (path.parent / data['holderPublicKey']).open('rb') as stream:
        holder = stream.read(1953)
    if len(holder) != 1952 or not any(holder):
        raise ValueError('expected raw ML-DSA-65 public holder key')
    channels = [channel_commitment(path.parent / data['channelPublicKeys'][p]) for p in PURPOSES]
    reservations = [digest(data['controlReservations'][p], 64) for p in PURPOSES]
    return b''.join((digest(data['fundingTransaction'], 64),
                     struct.pack('<IQ', data['fundingIndex'], data['lot']), digest(data['owner'], 64),
                     holder, *channels, *reservations,
                     struct.pack('<QQQ', data['amountSompi'], data['fromDaa'], data['untilExclusiveDaa'])))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('terms', type=Path, help='canonical Borsh lease, or public JSON terms with --encode-terms-out')
    parser.add_argument('--encode-terms-out', type=Path,
                        help='encode JSON terms and write a new 2500-byte lease for the recovery plan')
    parser.add_argument('--ruleset', required=True)
    parser.add_argument('--channel-public-keys', nargs=3, type=Path, metavar=('EXEC', 'PANEL', 'ROLE'),
                        help='verify the three raw ML-DSA-65 public communication keys against this lease')
    parser.add_argument('--signature', type=Path, help='detached ML-DSA-87 bond-owner signature')
    parser.add_argument('--carrier-out', type=Path, help='assemble registration payload in a new file')
    args = parser.parse_args()
    if bool(args.signature) != bool(args.carrier_out):
        parser.error('--signature and --carrier-out must be supplied together')
    try:
        body = encode_terms(args.terms) if args.encode_terms_out else args.terms.read_bytes()
    except (ValueError, TypeError, OSError) as error:
        parser.error(str(error))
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
    if args.encode_terms_out and args.signature:
        parser.error('encode the public terms before attaching their owner signature')
    if args.encode_terms_out:
        with args.encode_terms_out.open('xb') as out:
            out.write(body)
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
