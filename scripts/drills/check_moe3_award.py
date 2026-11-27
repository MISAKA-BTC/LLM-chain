"""Compare one private MOE3 award on three local peers without creating a snapshot."""
import argparse
from contextlib import ExitStack, closing
from io import BytesIO
import json
from pathlib import Path
import subprocess

from misaka_wrpc_json import WsRpc
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, hash64, require


def observe(args):
    require(len(set(args.ports)) == 3, 'expected three distinct local peer ports')
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=port))) for port in args.ports]
        def sinks():
            return [hash64(p.call('getBlockDagInfo')['sink']) for p in peers]
        selected = sinks()
        require(len(set(selected)) == 1, 'peers disagree on the selected tip')
        tip = selected[0]
        with BytesIO() as data:
            capture = pinned_carriage(peers[0], tip, data)
            for peer in peers[1:]:
                require(pinned_carriage(peer, tip) == capture, 'selected state carriage differs across peers')
            require(sinks() == selected, 'selected tip moved during capture')
            blocks = [block_read(p, tip)['header'] for p in peers]
            identities = [p.call('getPalwNodeStatus') for p in peers]
            raw = subprocess.check_output([
                args.reader.resolve(), '--read-moe3-award', args.config.resolve(), 'fow1-public-final-v1', '/dev/stdin',
                capture['parent'], capture['root'], args.claim, args.attempt, args.work, args.model, args.reservation
            ], input=data.getvalue(), timeout=60)
            award = json.loads(raw)
            require(all(h['palwStateRoot'] == award['committedRoot'] for h in blocks), 'header opening mismatch')
            require(all(p['pruningImportStable'] and p['genesisHash'] == award['genesisHash']
                        and p['consensusParamsId'] == award['consensusParamsId'] for p in identities),
                    'peer genesis, profile, or import status mismatch')
        return dict(ports=args.ports, selectedTip=tip, carriage=capture, award=award)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reader', type=Path)
    parser.add_argument('config', type=Path)
    for field in ('claim', 'attempt', 'work', 'model', 'reservation'):
        parser.add_argument(field)
    parser.add_argument('--ports', type=int, nargs=3, required=True)
    print(json.dumps(observe(parser.parse_args()), indent=2))
