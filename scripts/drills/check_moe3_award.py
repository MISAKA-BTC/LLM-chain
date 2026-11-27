"""Compare one private MOE3 award on three local peers without creating a snapshot."""
import argparse
from contextlib import ExitStack, closing
from io import BytesIO
import json
from pathlib import Path
import subprocess

from misaka_wrpc_json import WsRpc
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import hash64, require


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
            raw = subprocess.check_output([
                args.reader.resolve(), capture['parent'], args.claim, args.attempt, args.work, args.model, args.reservation
            ], input=data.getvalue(), timeout=60)
        return dict(ports=args.ports, selectedTip=tip, carriage=capture, award=json.loads(raw))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reader', type=Path)
    for field in ('claim', 'attempt', 'work', 'model', 'reservation'):
        parser.add_argument(field)
    parser.add_argument('--ports', type=int, nargs=3, required=True)
    print(json.dumps(observe(parser.parse_args()), indent=2))
