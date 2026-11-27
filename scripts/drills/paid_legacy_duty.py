"""Submit one independent BASE0 claim or verifier/Court duty on the existing paid v9 peers.

Each request names card, fee_card, fee_point, fee_entry, fee_daa, fee_cap and
stage. Fee inputs belong to the named isolated drill card. Open takes type=open,
nonce (32 octets) and material_dir (the node’s configured retained-material directory).
Attest takes type=attest, claim and the accepted FPC1 material. Reserve takes
type=reserve and claim. Prosecute takes type=prosecute, claim, leaf and the
independently retained FPC1 for an already faulty Final with a live reservation.
The original DAA fences, maturity, draw, licence and Court obligations apply.
The three nodes must already mine and serve the material through their configured
providers. A successful submission is recorded only after selected acceptance
and the committed native effect. Keep the FPC1 through its signed retention term.
"""
import argparse
from contextlib import ExitStack, closing
import json
from pathlib import Path
import shutil
import subprocess
import sys
import time

from check_moe3_award import read_state
from misaka_wrpc_json import WsRpc
from palw_devnet_volume import S3_DEFAULT_RUN_GROWTH, S3_FREE_FLOOR, volume_writer
from protected_claim_observation import block_read, chain_read, hash64, require


def run(args, log):
    with args.request.open() as stream:
        request = json.load(stream)
    stage = request['stage']
    role = stage['type']
    require(role in ('open', 'attest', 'reserve', 'prosecute'), 'unknown duty')
    if role == 'open':
        material = Path(stage['material_dir'])
        require(material.is_absolute() and material.stat().st_dev == args.output.parent.stat().st_dev,
                'the new FPC1 must use the budgeted volume and an absolute path')
    start_free = shutil.disk_usage(args.output.parent).free
    end = time.monotonic() + args.timeout

    def budget():
        free = shutil.disk_usage(args.output.parent).free
        require(time.monotonic() < end, 'wall time exceeded')
        require(free >= args.min_free_bytes and start_free - free < args.max_growth_bytes, 'disk budget exceeded')

    def record(**data):
        log.write(json.dumps(data, separators=(',', ':')) + '\n')
        log.flush()

    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc('127.0.0.1', port))) for port in args.ports]
        genesis = json.loads(subprocess.check_output([
            args.reader.resolve(), '--describe', args.config.resolve(), args.profile
        ], timeout=args.timeout))['genesis']
        for peer in peers:
            block_read(peer, genesis)

        def common_tip():
            while True:
                budget()
                tips = [peer.call('getBlockDagInfo')['sink'] for peer in peers]
                if len(set(tips)) == 1:
                    return hash64(tips[0])
                time.sleep(0.25)

        before = common_tip()
        _, built = read_state(args, peers, before, '--build-legacy-duty', [args.request.resolve()])
        claim = hash64(built['claim'])
        require(len(built['transactions']) == 1 and stage.get('claim', claim) == claim, 'different duty carrier')
        budget()
        tx = peers[0].call('submitTransaction', {'transaction': built['transactions'][0], 'allowOrphan': False})
        txid = hash64(tx['transactionId'])
        record(genesis=genesis, stage=role, claim=claim, submitted=txid, before=before)
        previous = before
        while True:
            tip = common_tip()
            if tip != previous:
                path = chain_read(peers[0], before, args.max_blocks, tip=tip)
                accepted = [r['acceptingBlockHash'] for r in path['acceptedTransactionIds'] if txid in r['acceptedTransactionIds']]
                if accepted:
                    require(len(accepted) == 1, 'multiple accepting blocks')
                    for peer in peers[1:]:
                        remote = chain_read(peer, before, args.max_blocks, tip=tip)
                        require(remote == path, 'peer acceptance differs')
                    _, state = read_state(args, peers, tip, '--read-legacy-duty', [claim, str(request['card'])])
                    done = {'open': state['present'] and (state['unspent'] or 0) > 0,
                            'attest': state['attested'] and (state['gateCLotSompi'] or 0) > 0,
                            'reserve': state['reserved'], 'prosecute': (state['collectedSompi'] or 0) > 0}[role]
                    if done:
                        record(accepted=accepted[0], selectedChild=tip, state=state)
                        return
                previous = tip
            time.sleep(0.25)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ('reader', 'config', 'request', 'output'):
        p.add_argument('--' + name, required=True, type=Path)
    p.add_argument('--ports', type=int, nargs=3, required=True)
    p.add_argument('--timeout', required=True, type=int)
    p.add_argument('--max-blocks', required=True, type=int)
    p.add_argument('--min-free-bytes', type=int, default=S3_FREE_FLOOR)
    p.add_argument('--max-growth-bytes', type=int, default=S3_DEFAULT_RUN_GROWTH)
    args = p.parse_args()
    args.profile = 'fow1-paid-qf1-v1'
    require(len(set(args.ports)) == 3 and min(args.timeout, args.max_blocks, args.min_free_bytes, args.max_growth_bytes) > 0,
            'three local peers and positive budgets required')
    with volume_writer(args.output.parent, args.min_free_bytes, args.max_growth_bytes), args.output.open('x') as log:
        try:
            run(args, log)
        except Exception as error:
            log.write(json.dumps({'error': str(error)}) + '\n')
            raise


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        print(error, file=sys.stderr)
        sys.exit(1)
