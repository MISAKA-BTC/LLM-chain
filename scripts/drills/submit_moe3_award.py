"""Submit a signed private award to one peer and record its first receipt on three peers."""
import argparse
from contextlib import ExitStack, closing
import json
from pathlib import Path
import time

from misaka_wrpc_json import WsRpc
from protected_claim_observation import block_read, consensus_params_id, hash64, require


def missing(peer, award):
    try:
        peer.call('getBlock', dict(hash=award, includeTransactions=False))
    except RuntimeError as error:
        if any(message + award in str(error) for message in ('cannot find full block ', 'cannot find header ')):
            return True
        raise
    return False


def submit(args):
    require(len(set(args.ports)) == 3, 'expected three distinct localhost RPC ports')
    with args.block.open('rb') as stream:
        raw = stream.read((64 << 20) + 1)
    require(len(raw) <= 64 << 20, 'signed block exceeds fixture input limit')
    block = json.loads(raw)
    award = hash64(block['header']['hash'])
    source = hash64(args.source)
    require(sum(t.get('payload') == b'MOE3PAY1'.hex() for t in block['transactions']) == 1, 'missing unique MOE3 award marker')
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p, timeout=10))) for p in args.ports]
        ids = [peer.call('getInfo')['p2pId'] for peer in peers]
        require(len(set(ids)) == 3 and all(ids), 'RPC ports do not represent three distinct nodes')
        topology = {}
        for node_id, peer in zip(ids, peers):
            adjacent = {row['id'] for row in peer.call('getConnectedPeerInfo')['peerInfo']}
            require(adjacent and adjacent <= set(ids) - {node_id}, 'unexpected isolated devnet topology')
            topology[node_id] = sorted(adjacent)
            status = peer.call('getPalwNodeStatus')
            require(status['genesisHash'] == args.genesis and status['consensusParamsId'] == args.params
                    and status['pruningImportStable'], 'peer profile or import mismatch')
            require(peer.call('getBlockDagInfo')['sink'] == source and missing(peer, award),
                    'award already known or selected funding block changed')
        start = time.monotonic()
        report = peers[0].call('submitBlock', dict(block=block, allowNonDAABlocks=False))['report']
        require(report['type'] == 'success', f'award rejected: {report}')
        received = {}
        while len(received) < len(peers):
            require(time.monotonic() - start < 60, 'award propagation deadline exceeded')
            for port, peer in zip(args.ports, peers):
                if port in received or peer.call('getBlockDagInfo')['sink'] != award:
                    continue
                row = block_read(peer, award, transactions=True)
                require(row['verboseData']['selectedParentHash'] == source, 'award selects another funding block')
                require(row['header']['hashMerkleRoot'] == block['header']['hashMerkleRoot'], 'award Merkle root changed')
                received[port] = round((time.monotonic() - start) * 1000)
            if len(received) < len(peers):
                time.sleep(0.1)
    return dict(genesis=args.genesis, consensusParamsId=args.params, source=source, awardBlock=award,
                submittedPort=args.ports[0], ports=args.ports, nodeIds=ids, topology=topology, report=report, selectedAfterMs=received)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('block', type=Path)
    parser.add_argument('--source', type=hash64, required=True)
    parser.add_argument('--genesis', type=hash64, required=True)
    parser.add_argument('--params', type=consensus_params_id, required=True)
    parser.add_argument('--ports', type=int, nargs=3, required=True)
    print(json.dumps(submit(parser.parse_args()), indent=2))
