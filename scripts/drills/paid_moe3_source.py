"""Arm a paid-profile source miner at a three-peer Final cut and capture its funded child."""
from paid_profiles import PAID_PROFILES, PAID_V9
import argparse
from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from misaka_wrpc_json import WsRpc
from palw_devnet_volume import S3_DEFAULT_RUN_GROWTH, S3_FREE_FLOOR, volume_writer
from protected_claim_observation import block_read, chain_read, hash64, require


def publish(path, value):
    with tempfile.NamedTemporaryFile(mode='w', dir=path.parent) as tmp:
        json.dump(value, tmp, separators=(',', ':'))
        tmp.flush()
        os.fsync(tmp.fileno())
        os.link(tmp.name, path)
    # Signing callers can submit after this returns. The new directory entry
    # must survive a restart as well as the bytes in its inode.
    directory = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def capture(args, *, held_budget=None, floor_turn=None):
    final = json.loads((args.final_dir / 'result.json').read_text())
    packet = json.loads((args.final_dir / 'final-submitted.json').read_text())['packet']
    require(packet['result']['claim'] == final['claim'] and packet['attempt'] == final['attempt']
            and packet['close'] == final['close'], 'Final packet names another job')
    fields = [final['claim'], final['attempt'], final['close'], str(final['slot']), packet['reservation']]
    request = json.loads(subprocess.check_output([
        args.reader, '--build-moe3-source-request', args.config, '--profile', args.profile, *fields
    ], timeout=30))
    final_cut = hash64(final['selectedChild'])
    script = bytes.fromhex(request['expectedMinerScript'])
    require(request['genesis'] == final['genesis'] and script, 'unexpected funding profile or script')
    require(args.output.parent.stat().st_dev == args.permit.parent.stat().st_dev and not args.output.exists(),
            'source capture needs a fresh output on the permit volume')
    with ExitStack() as stack:
        if held_budget is None:
            stack.enter_context(volume_writer(args.output, S3_FREE_FLOOR, S3_DEFAULT_RUN_GROWTH))
        else:
            held_budget()
        peers = [stack.enter_context(closing(WsRpc(port=p, timeout=10))) for p in args.ports]
        require(len({p.call('getInfo')['p2pId'] for p in peers}) == 3, 'expected three independent nodes')
        parent = hash64(peers[0].call('getBlockDagInfo')['sink'])
        for peer in peers:
            status = peer.call('getPalwNodeStatus')
            require(status['genesisHash'] == final['genesis'] and status['pruningImportStable']
                    and peer.call('getBlockDagInfo')['sink'] == parent, 'source peers disagree on the selected parent')
            if parent != final_cut:
                chain_read(peer, final_cut, 4096, tip=parent, include_transactions=False)
        require(all(p.call('getBlockDagInfo')['sink'] == parent for p in peers), 'source parent changed while checking Final ancestry')
        free = shutil.disk_usage(args.output.parent).free
        limit = time.monotonic() + args.timeout
        publish(args.permit, dict(parent=parent, extraData=request['extraData']))
        permit_stat = args.permit.stat()
        try:
            if floor_turn is not None:
                stack.enter_context(floor_turn(parent))
            while time.monotonic() < limit:
                if held_budget is None:
                    require(shutil.disk_usage(args.output.parent).free > max(S3_FREE_FLOOR, free - S3_DEFAULT_RUN_GROWTH),
                            'source capture exhausted its disk budget')
                else:
                    held_budget()
                tips = [hash64(p.call('getBlockDagInfo')['sink']) for p in peers]
                children = set(tips) - {parent}
                require(len(children) <= 1, 'source peers selected competing blocks')
                if children:
                    tip = next(iter(children))
                    child = block_read(peers[tips.index(tip)], tip, transactions=True)
                    coinbase = bytes.fromhex(child['transactions'][0]['payload'])
                    require(child['verboseData']['selectedParentHash'] == parent and len(coinbase) >= 19
                            and int.from_bytes(coinbase[8:16], 'little') > 0 and coinbase[16:18] == bytes(2)
                            and coinbase[18] == len(script) and coinbase[19:19 + len(script)] == script,
                            'selected child does not fund the Final job')
                    if all(t == tip for t in tips):
                        publish(args.output, child)
                        return dict(source=tip, parent=parent, finalCut=final_cut, reservation=packet['reservation'], claim=final['claim'])
                time.sleep(0.2)
            raise TimeoutError('no common funded source within the run window')
        finally:
            if args.permit.exists() and os.path.samestat(permit_stat, args.permit.stat()):
                args.permit.unlink()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--profile', choices=PAID_PROFILES, default=PAID_V9)
    for field in ('reader', 'config', 'final_dir', 'permit', 'output'):
        parser.add_argument(field, type=Path)
    parser.add_argument('--ports', nargs=3, type=int, required=True)
    parser.add_argument('--timeout', type=int, default=120)
    print(json.dumps(capture(parser.parse_args()), indent=2))
