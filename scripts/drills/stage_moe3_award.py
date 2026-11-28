"""Stage a paid Final's signed MOE3 carriers on its selected funding block."""
from paid_profiles import PAID_PROFILES, PAID_V9
import argparse
from contextlib import closing
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from misaka_wrpc_json import WsRpc
from paid_moe3_source import publish
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, hash64, require


def stage(args):
    trial = json.loads((args.trial / 'result.json').read_text())
    source = hash64(args.source)
    spec = json.loads(args.request.read_text())
    require(spec['operation']['stage'] == 'award', 'expected an award fee request')
    original = args.trial / 'original-block.json'
    with closing(WsRpc(port=args.port, timeout=10)) as peer:
        def selected():
            require(peer.call('getBlockDagInfo')['sink'] == source, 'funding source is no longer selected')
            require(peer.call('getPalwNodeStatus')['genesisHash'] == trial['genesis'], 'paid trial genesis differs')

        selected()
        block = block_read(peer, source, transactions=True)
        if args.packet.exists():
            built = json.loads(args.packet.read_text())
        else:
            with TemporaryDirectory(dir=args.packet.parent) as scratch:
                folder = Path(scratch)
                body = folder / 'source.json'
                body.write_text(json.dumps(block))
                state = folder / 'state.borsh'
                with state.open('xb') as stream:
                    view = pinned_carriage(peer, source, stream)
                require(view['parent'] == block['verboseData']['selectedParentHash'], 'carriage parent differs')
                spec.update(close_block=str((args.trial / 'close-block.json').resolve()), slot=trial['slot'])
                spec['operation'].update(original_block=str(original.resolve()), source_block=str(body))
                request = folder / 'request.json'
                request.write_text(json.dumps(spec))
                built = json.loads(subprocess.check_output([
                    args.fixture, '--execute-paid-qf1', args.config, args.profile,
                    state, view['parent'], view['root'], request], timeout=args.timeout))
            # Retain the same signatures before the first mempool mutation so partial submission can resume.
            publish(args.packet, built)
        packet = built['result']
        require(built['attempt'] == trial['attempt'] and built['close'] == trial['close']
                and packet['claim'] == trial['claim'] and packet['work'] == trial['work']
                and packet['source'] == source and packet['sourceParent'] == block['verboseData']['selectedParentHash'],
                'signed packet does not belong to this selected source and paid trial')
        ids, txs = packet['transactionIds'], packet['transactions']
        require(len(ids) == len(set(ids)) == len(txs) == 3, 'expected three independently funded carriers')
        require([bytes.fromhex(tx['payload'])[:8] for tx in txs] == [b'MOE3PAY1', b'MOE2REF2', b'TB1QFW01'],
                'award packet carrier layout differs')
        for index in (1, 2, 0):  # The local producer arms on the award marker.
            selected()
            txid = ids[index]
            try:
                reply = peer.call('submitTransaction', dict(transaction=txs[index], allowOrphan=False))
            except RuntimeError:
                entry = peer.call('getMempoolEntry', dict(transactionId=txid, includeOrphanPool=False,
                                                          filterTransactionPool=False))['mempoolEntry']
                require(not entry['is_orphan'] and entry['transaction']['verboseData']['transactionId'] == txid
                        and entry['transaction']['payload'] == txs[index]['payload'], 'carrier missing from producer mempool')
            else:
                require(reply['transactionId'] == txid, 'accepted transaction differs from signed carrier')
        selected()
    return dict(source=source, claim=trial['claim'], attempt=trial['attempt'], transactionIds=ids)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--profile', choices=PAID_PROFILES, default=PAID_V9)
    for name in ('trial', 'fixture', 'config', 'request', 'packet'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--source', type=hash64, required=True)
    parser.add_argument('--port', type=int, required=True)
    parser.add_argument('--timeout', type=int, default=120)
    print(json.dumps(stage(parser.parse_args())))
