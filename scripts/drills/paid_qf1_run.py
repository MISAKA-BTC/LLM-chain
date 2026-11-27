"""Submit one real-model paid trial on an already prepared, running local devnet."""
import argparse
from contextlib import ExitStack, closing
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from misaka_wrpc_json import WsRpc
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, hash64, require


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--fixture', type=Path, required=True)
    parser.add_argument('--config', type=Path, required=True)
    parser.add_argument('--ports', type=int, nargs=3, required=True, metavar=('PRODUCER', 'PANEL', 'OBSERVER'))
    parser.add_argument('--preparation-child', type=hash64, required=True)
    for role in ('close', 'original', 'replay', 'final'):
        parser.add_argument('--' + role, type=Path, required=True, help='local JSON request for this stage')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--timeout', type=int, required=True, help='total run budget in seconds')
    parser.add_argument('--max-blocks', type=int, required=True, help='maximum chain advance per submission')
    parser.add_argument('--min-free-bytes', type=int, default=12 * 1024**3)
    parser.add_argument('--max-growth-bytes', type=int, default=256 * 1024**2)
    args = parser.parse_args()
    require(len(set(args.ports)) == 3 and args.timeout > 0 and args.max_blocks > 0 and args.min_free_bytes > 0 and args.max_growth_bytes > 0,
            'three distinct local peers and positive budgets required')
    profile = 'fow1-paid-qf1-v1'
    args.output.mkdir(parents=True, exist_ok=False)
    start_free = shutil.disk_usage(args.output).free
    require(start_free >= args.min_free_bytes + args.max_growth_bytes, 'insufficient free space for the trial and reserve')
    deadline = time.monotonic() + args.timeout

    def remaining():
        left = deadline - time.monotonic()
        require(left > 0, 'paid trial exceeded wall clock budget')
        free = shutil.disk_usage(args.output).free
        require(free >= args.min_free_bytes and start_free - free < args.max_growth_bytes, 'paid trial hit disk budget')
        return left

    def run(command, *params):
        argv = [str(args.fixture), command, str(args.config), profile, *map(str, params)]
        with subprocess.Popen(argv, stdout=subprocess.PIPE) as child:
            try:
                while True:
                    try:
                        output, _ = child.communicate(timeout=min(0.5, remaining()))
                        break
                    except subprocess.TimeoutExpired:
                        continue
                if child.returncode:
                    raise subprocess.CalledProcessError(child.returncode, argv)
                remaining()
                return json.loads(output)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait()

    def save(name, value):
        path = args.output / name
        with path.open('x') as stream:
            json.dump(value, stream, separators=(',', ':'))
        return path

    with ExitStack() as stack:
        clients = [stack.enter_context(closing(WsRpc('127.0.0.1', p))) for p in args.ports]
        genesis = run('--describe')['genesis']
        require(all(c.call('getBlock', {'hash':genesis,'includeTransactions':False})['block']['header']['hash'] == genesis
                    for c in clients), 'different private genesis')
        def common_tip():
            while True:
                remaining()
                tips = [c.call('getBlockDagInfo')['sink'] for c in clients]
                if len(set(tips)) == 1:
                    return hash64(tips[0])
                time.sleep(0.25)

        def from_state(client, child, command, *params):
            with tempfile.NamedTemporaryFile(dir=args.output) as fd:
                cut = pinned_carriage(client, child, fd)
                fd.flush()
                return run(command, fd.name, cut['parent'], cut['root'], *params)

        def wait_state(client, condition, *params):
            previous = None
            while True:
                tip = common_tip()
                if tip != previous:
                    audit = from_state(client, tip, '--read-paid-qf1', *params)
                    if condition(audit):
                        return tip, audit
                    previous = tip
                time.sleep(0.25)

        def submit(stage, client, built):
            packet = built.get('result', built)
            txs = packet['transactions']
            require(txs, 'empty carrier group')
            before = common_tip()
            height = block_read(client, before)['header']['blueScore']
            ids = [client.call('submitTransaction', {'transaction':tx, 'allowOrphan':False})['transactionId'] for tx in txs]
            save(stage + '-submitted.json', {'before': before, 'transactionIds': ids, 'packet': built})
            cursor = before
            while True:
                tip = common_tip()
                if tip != cursor:
                    require(block_read(client, tip)['header']['blueScore'] - height <= args.max_blocks, 'block budget exceeded')
                    page = client.call('getVirtualChainFromBlock', {'startHash':cursor, 'includeAcceptedTransactionIds':False})
                    require(not page.get('removedChainBlockHashes'), 'submitted chain reorganized')
                    for carrying in page['addedChainBlockHashes']:
                        block = block_read(client, carrying, transactions=True)
                        have = {t['verboseData']['transactionId']: t for t in block['transactions']}
                        if any(i in have for i in ids):
                            require(all(i in have and have[i]['payload'] == t['payload'] for i,t in zip(ids,txs)),
                                    'funded carriers split across blocks or changed')
                            marker = packet.get('marker', packet.get('freeze'))
                            if marker:
                                coinbase = bytes.fromhex(block['transactions'][0]['payload'])
                                start = 19 + coinbase[18]
                                require(coinbase[start:start+64].hex() == marker, 'native coinbase action marker differs')
                            return carrying, save(stage + '-block.json', block)
                        cursor = carrying
                time.sleep(0.25)

        close_request = json.loads(args.close.read_text())
        close_request['parent'] = common_tip()
        close_plan = save('close-request.json', close_request)
        built = from_state(clients[0], args.preparation_child, '--build-paid-qf1-close', close_plan)
        close, close_file = submit('close', clients[0], built)
        slot = built['slot']
        claim = original_block = work = attempt = None
        for stage, client, template in [('original',clients[0],args.original),('replay',clients[1],args.replay),('final',clients[0],args.final)]:
            spec = json.loads(template.read_text())
            require(spec['operation']['stage'] == stage, 'request selects another paid stage')
            spec.update(close_block=str(close_file.resolve()),slot=slot)
            if stage == 'original':
                tip, audit = wait_state(client, lambda row: row['certificate'] is not None, close)
            else:
                spec['operation']['original_block'] = str(original_block.resolve())
                condition = (lambda row: row['draw'] and len(row['draw']) == 1) if stage == 'replay' else (lambda row: row['replayVerified'])
                tip, audit = wait_state(client, condition, close, claim)
            save(stage + '-before.json', audit)
            built = from_state(client, tip, '--execute-paid-qf1', save(stage + '-request.json',spec))
            if stage == 'original' and built.get('won') is False:
                save('result.json', built)
                raise SystemExit(3)
            packet = built['result']
            require(built['close'] == close and (attempt is None or built['attempt'] == attempt), 'EXEC identity changed')
            attempt = built['attempt']
            require(claim is None or packet['claim'] == claim, 'Original changed')
            claim = packet['claim']
            carrying, path = submit(stage, client, built)
            if stage == 'original':
                original_block = path
            elif stage == 'final':
                work = packet['work']
        tip, _ = wait_state(clients[2], lambda row: row.get('workOwner') == row.get('attemptOwner') == claim, close, claim, work, attempt)
        rows = [from_state(c, tip, '--read-paid-qf1', close, claim, work, attempt) for c in clients]
        require(all(r == rows[0] for r in rows), 'peer Final state differs')
        save('result.json', {'genesis':genesis,'selectedChild':tip,'close':close,'slot':slot,'claim':claim,'work':work,
                             'attempt':attempt,'finalBlock':carrying,'state':rows[0]})

if __name__ == '__main__':
    main()
