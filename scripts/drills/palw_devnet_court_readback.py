"""Match a live private Studio claim's Court carrier transactions on its three peers."""
import argparse
from contextlib import closing
import json
from pathlib import Path
import re

from misaka_wrpc_json import WsRpc
from palw_devnet_run import latest
from protected_claim_observation import block_read, chain_read, hash64, require
from protected_registration_workflow import chain_identity, write_new


def court_readback(home):
    original = json.loads((latest(home) / 'studio/original.json').read_bytes())
    expected, origin = original['expected'], original['origin']
    claim = hash64(expected['claim'])
    pattern = re.compile(r'submitted (DisputeReservedV1|DisputeReleasedV1) for court session '
                         + claim + r' round (\d+) in tx ([0-9a-f]{128})(?![0-9a-f])')
    submitted, replay = {}, []
    for path in sorted(home.glob('run-*/clock/peer-*.log')):
        with path.open(errors='replace') as stream:
            for line in stream:
                if claim not in line:
                    continue
                match = pattern.search(line)
                if match:
                    submitted[match[3]] = dict(kind=match[1], round=int(match[2]), peer=path.stem)
                if 'withdrawing its reservation' in line and 'reproduced the protected prompt' in line:
                    replay.append(dict(peer=path.stem, record=line.strip()))

    require({row['kind'] for row in submitted.values()} == {'DisputeReservedV1', 'DisputeReleasedV1'},
            'no complete Court reservation/release submission observed yet')
    config = json.loads((home / 'run.json').read_bytes())
    require(len(config['peers']) == 3, 'expected the private three-peer topology')
    peers = []
    for peer in config['peers']:
        with closing(WsRpc('127.0.0.1', peer['json'], timeout=30)) as rpc:
            chain_identity(rpc, expected)
            cursor = origin['acceptingBlock']
            accepted = {}
            remaining = 12000
            while remaining and len(accepted) < len(submitted):
                page = chain_read(rpc, cursor, remaining)
                for row in page['acceptedTransactionIds']:
                    for ordinal, txid in enumerate(row['acceptedTransactionIds']):
                        if txid in submitted:
                            require(txid not in accepted, 'Court carrier accepted at multiple positions')
                            block = block_read(rpc, row['acceptingBlockHash'])
                            require(block['verboseData']['isChainBlock'], 'Court carrier left the selected chain')
                            accepted[txid] = dict(block=row['acceptingBlockHash'], daa=block['header']['daaScore'], ordinal=ordinal)
                added = page['addedChainBlockHashes']
                if not added:
                    break
                remaining -= len(added)
                cursor = added[-1]
            peers.append(dict(port=peer['json'], accepted=accepted))
    require(all(peer['accepted'] == peers[0]['accepted'] for peer in peers), 'peer Court acceptance differs')
    return dict(claim=claim, submitted=submitted, peerReadbacks=peers, completedReplay=replay)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--home', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    report = court_readback(args.home)
    write_new(args.output, report)
    count = len(report['peerReadbacks'][0]['accepted'])
    print(f'{count}/{len(report["submitted"])} Court carriers accepted at identical positions on three peers')
    raise SystemExit(0 if count == len(report['submitted']) else 2)
