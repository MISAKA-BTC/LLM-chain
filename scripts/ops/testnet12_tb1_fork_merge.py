"""Observe the native merge and its history. Never build or submit a block."""
from pathlib import Path
import subprocess

from testnet12_tb1_restore_fleet import canonical, digest, load, local, require, store
from testnet12_tb1_trial_progress import linked_permit


def check_node(build, pin):
    # source() already validated the executable, paired CLI and original DB.
    # Probe only the pinned local help, before copying DBs or starting peers.
    node = Path(build['directory'])/'bin'/local.NODE
    require(digest(node) == pin, 'changed merge candidate')
    output = subprocess.check_output([str(node), '--help'], timeout=15, text=True)
    require('Isolated heartbeat restriction: mergeCoinbaseOnlySink + otherParent + daa' in output.splitlines(),
            'checkpoint node lacks the exact two-parent restriction')


def exact_parents(dag, selected, other):
    parents = sorted([selected, other])
    return (selected != other and dag['sink'] == selected and sorted(dag['virtualParentHashes']) == parents
            and sorted(dag['tipHashes']) == parents)


def merged_tip(dag, tip):
    return dag['sink'] == tip and dag['virtualParentHashes'] == dag['tipHashes'] == [tip]


def request(observations, selected, other):
    require(len(observations) == 8 and all(exact_parents(d, selected, other) for d in observations),
            'all eight nodes must already know both parents')
    daa = observations[0]['virtualDaaScore']
    require(type(daa) is int and 0 <= daa < 2**64 and all(d['virtualDaaScore'] == daa for d in observations),
            'different virtual clocks')
    return dict(mergeCoinbaseOnlySink=selected, otherParent=other, daa=daa)


def verify(block, constraint, previous):
    h, v = block['header'], block['verboseData']
    selected, side = constraint['mergeCoinbaseOnlySink'], constraint['otherParent']
    hashes = sorted([selected, side])
    require(selected != side and previous['hash'] == selected and h['hash'] == v['hash']
            and h['hash'] not in hashes and v['selectedParentHash'] == selected and v['isChainBlock'] is True
            and h['powAlgoId'] == 8 and v['blockKind'] == 'LEGACY_HEARTBEAT'
            and h['daaScore'] == constraint['daa'] and h['timestamp'] > previous['timestamp']
            and sorted(h['parentsByLevel'][0]) == hashes
            and sorted(v['mergeSetBluesHashes'] + v['mergeSetRedsHashes']) == hashes
            and selected in v['mergeSetBluesHashes']
            and h['blueScore'] == previous['blueScore'] + len(v['mergeSetBluesHashes']),
            'native selected merge did not include both parents')
    txs = block['transactions']
    require(len(txs) == 1 and txs[0]['subnetworkId'] == '01'+'00'*19 and not txs[0]['inputs']
            and [txs[0]['verboseData']['transactionId']] == v['transactionIds'], 'unexpected merge body')
    return h['hash']


def read_body(peer, h):
    return peer.call('getBlock', dict(hash=h, includeTransactions=True))['block']


def verify_retained(peer, root, tip):
    """Verify that IBD imported the side body, even though it is no longer a tip."""
    row = load(root/'merge.json')
    block = read_body(peer, tip)
    require(verify(block, row['constraint'], load(root/'long3.json')['block']['header']) == tip
            and block['header'] == row['block']['header'], 'different merge header')
    short = read_body(peer, row['constraint']['otherParent'])
    retained = load(root/'short1.json')['block']
    require(short['header'] == retained['header'] and not short['verboseData']['isHeaderOnly']
            and short['verboseData']['transactionIds'] == retained['verboseData']['transactionIds']
            and len(short['transactions']) == len(retained['transactions']) == 1
            and {k:v for k,v in short['transactions'][0].items() if k != 'verboseData'}
            == {k:v for k,v in retained['transactions'][0].items() if k != 'verboseData'},
            'missing or different side body')
    return dict(side=short['header']['hash'], merge=tip, transactions=short['verboseData']['transactionIds'])


def advance(root, peers, common, long, short, tick, wait, topology, snapshot, baseline, delta, guard):
    old = long[-1]
    def dags():
        return [peer.call('getBlockDagInfo', {}) for peer in peers]

    wait(lambda: all(exact_parents(d, old, short) for d in dags()), 35, 'side missing before merge')
    require(topology(), 'unexpected merge network')
    constraint = request(dags(), old, short)
    path = root/'node-5/heartbeat-permit.json'
    with linked_permit(path, canonical(constraint)):
        tick()
        wait(lambda: peers[4].call('getBlockDagInfo', {})['sink'] != old, 180, 'native merge timeout')
    tip = peers[4].call('getBlockDagInfo', {})['sink']
    wait(lambda: all(merged_tip(d, tip) for d in dags()), 45, 'missing merged tip')
    block = read_body(peers[4], tip)
    require(verify(block, constraint, load(root/'long3.json')['block']['header']) == tip,
            'changed merge point')
    pointer = path.with_suffix('.submitted-child').read_bytes()
    require(pointer == bytes.fromhex(old+tip) and not path.with_suffix('.submitted-child.tmp').exists(),
            'missing merge submission receipt')
    store(root/'merge.json', dict(constraint=constraint, block=block))
    require(snapshot('merged', range(8), tip) == baseline, 'asset change on merge')
    histories = []
    for i, peer in enumerate(peers):
        guard()
        ordinary = delta(peer, common)
        changed = delta(peer, short)
        require(ordinary['removedChainBlockHashes'] == [] and changed['removedChainBlockHashes'] == [short]
                and ordinary['addedChainBlockHashes'] == changed['addedChainBlockHashes'] == long+[tip],
                'merge did not extend the selected history')
        history = dict(common=ordinary, switch=changed, bodies=verify_retained(peer, root, tip))
        store(root/f'merged-path-{i+1}.json', history)
        histories.append(history)
    require(all(v == histories[0] for v in histories), 'different merged histories')
    return tip
