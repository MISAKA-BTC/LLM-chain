"""Print one unsigned testnet-12 Funding document from the approved initial fee outpoints."""
import argparse
import hashlib
import json
from pathlib import Path

EVIDENCE = Path(__file__).resolve().parents[2] / 'docs/evidence/palw'


def pinned_json(name, digest):
    raw = (EVIDENCE / name).read_bytes()
    if hashlib.sha256(raw).hexdigest() != digest:
        raise ValueError(f'fee authorization evidence changed: {name}')
    return json.loads(raw)


def funding(stage, payer_seed):
    fees = pinned_json('testnet12-tb1-initial-fee-candidates.json',
                       '948d0a93ce6ce51e41d79dfd8da3bb45b1204037cb91ec2e7eafd153cb27eba8')
    roster = pinned_json('testnet12-tb1-successor-public/bond-owner-review.json',
                         '669db8463a326043a1c25e6187bedc1217ec640d47c48a0e8294f3d3e240e0ee')
    row, = (r for r in fees['transactions'] if r['stage'] == stage)
    bond = 0 if stage == 'recovery' else int(stage.removeprefix('bond-'))
    owner, = (c for c in roster['candidates'] if c['bondIndex'] == bond)
    txid, index = row['outpoint'].split(':')
    return dict(point=dict(transactionId=txid, index=int(index)),
                output=dict(value=row['amountSompi'], scriptPublicKey='000076c440' + owner['ownerAddressPayload'] + '88a6'),
                accepting_daa=row['confirmedDaa'], payer_seed=payer_seed, fee_cap=row['feeCapSompi'])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('stage', choices=('recovery', 'bond-7', 'bond-0', 'bond-5', 'bond-6'))
    parser.add_argument('--payer-seed', required=True, help='path on the signing host (never opened by this tool)')
    args = parser.parse_args()
    print(json.dumps(funding(args.stage, args.payer_seed), indent=2))
