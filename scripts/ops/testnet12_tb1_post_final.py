"""Offline comparison of isolated first-Job restart and genesis sync snapshots.

Use a separately pinned Final checkpoint. No network, signing, resubmission,
worker restart, qualification, award or public activation is authorized here.
"""
import argparse
from pathlib import Path

from paid_devnet_resume import read_committed_court_rows
from testnet12_bmr1_observe import SavedReplies
from testnet12_mad2_payments import canonical
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_selected_carrier import chained
from testnet12_tb1_continuous_setup import decode, read
from testnet12_tb1_first_checkpoint import recheck, sha
from testnet12_tb1_first_receipt import ORDER, path_to_child


def load(path):
    return decode(read(path, private=True))


def reference(session, checkpoint, digest):
    anchor = recheck(session, read(checkpoint, private=True), digest)
    proof = anchor['accepted']
    require(anchor['stage'] == 'Final' and anchor['jobCount'] == 1 and proof['stagesChecked'] == len(ORDER),
            'expected a complete single-Job checkpoint')

    def pinned(path):
        data = read(path, private=True)
        require(sha(data) == anchor['inputs'][str(path.relative_to(session))], 'changed reference input')
        return decode(data)

    drive = session/'runtime/drive'
    end = pinned(drive/f"view-{proof['blue']}.json")
    first = proof['accepted']['EXEC']['parent']
    start = pinned(drive/f'request-{first}.json')['before']
    path = path_to_child(drive, start, end['row'], pinned)
    points = [path[k] for k in sorted(path)]
    bodies = {}
    inputs = []
    for stage in ORDER:
        receipt = proof['accepted'][stage]
        parent = receipt['parent']
        point, = (p for p in points if p['sink'] == parent)
        data = pinned(drive/f"body-{point['blue']}.json")
        bodies[parent] = data['block']
        inputs.extend(x for tx in data['details'] for x in tx['inputs'])
    require(inputs and len(inputs) == len(set(inputs)), 'repeated selected input')
    return anchor, end, points, bodies, set(inputs)


def check_chain(page, points, blocks):
    """Check every acceptance batch up to the pinned sink, including intervening blocks."""
    hashes = [p['sink'] for p in points]
    groups = page['acceptedTransactionIds']
    require(page['removedChainBlockHashes'] == [] and page['addedChainBlockHashes'] == hashes[1:]
            and len(groups) == len(points)-1 and len(set(hashes)) == len(hashes), 'changed selected path')
    root = blocks[hashes[0]]['header']['acceptedIdMerkleRoot']
    seen = set()
    for parent, child, group in zip(points[:-1], points[1:], groups, strict=True):
        ids = group['acceptedTransactionIds']
        require(group['acceptingBlockHash'] == child['sink'] and child['parent'] == parent['sink']
                and len(ids) == parent['transactions'] and not seen.intersection(ids), 'invalid acceptance batch')
        seen.update(ids)
        if parent['sink'] in blocks:
            require(set(ids) == set(blocks[parent['sink']]['verboseData']['transactionIds']), 'changed accepted set')
        root = chained(root, ids)
        if child['sink'] in blocks:
            require(root == blocks[child['sink']]['header']['acceptedIdMerkleRoot'], 'acceptance root mismatch')


def check_blocks(rows, proof, points, bodies):
    blocks = {b['header']['hash']: b for b in rows}
    expected = {proof['accepted'][s][k] for s in ORDER for k in ('parent', 'acceptingBlock')}
    require(len(blocks) == len(rows) and set(blocks) == expected, 'wrong selected block set')
    index = {p['sink']: p for p in points}
    for key, block in blocks.items():
        h, v, point = block['header'], block['verboseData'], index[key]
        ids = [t['verboseData']['transactionId'] for t in block['transactions']]
        require(v['isChainBlock'] is True and v['hash'] == key and v['selectedParentHash'] == point['parent']
                and h['palwStateRoot'] == point['parentRoot'] and h['daaScore'] == point['daa']
                and h['blueScore'] == point['blue'] and ids == v['transactionIds']
                and len(ids) == point['transactions'], 'wrong selected header or body')
    for key, original in bodies.items():
        require(all(canonical(blocks[key][k]) == canonical(original[k]) for k in ('header', 'transactions')),
                'different signed stage')
    for stage in ORDER:
        receipt = proof['accepted'][stage]
        child = blocks[receipt['acceptingBlock']]['header']
        parent = blocks[receipt['parent']]
        require(child['acceptedIdMerkleRoot'] == receipt['acceptedRoot']
                == chained(parent['header']['acceptedIdMerkleRoot'], parent['verboseData']['transactionIds']),
                'different accepting commitment')
    return blocks


def next_read_daa(row):
    # The node's palw_next_block_daa_for_reads uses saturating u64 addition.
    require(uint(row['daa']) and uint(row['virtual']) and row['virtual'] >= row['daa'],
            'invalid selected or virtual DAA')
    return max(row['virtual'], min((1 << 64)-1, row['daa']+1))


def financial_state(state, end, claim, inputs):
    """The first Final is observed before any award. Never infer payment from Final."""
    row = end['row']
    reads = state['getPalwAcceptanceReads']
    require(reads['available'] is True and reads['sink'] == row['sink'] and reads['virtualDaa'] == row['virtual']
            and len(reads['outpoints']) == len(inputs) and {x['outpoint'] for x in reads['outpoints']} == inputs
            and all(x['present'] is False for x in reads['outpoints']), 'missing spend read or input still present')
    entries = state['getUtxosByAddresses']['entries']

    def key(entry):
        out = entry['outpoint']
        require(digest64(out['transactionId']) and uint(out['index']), 'invalid UTXO')
        return f"{out['transactionId']}:{out['index']}"

    keys = {key(entry) for entry in entries}
    require(keys and len(keys) == len(entries) and not keys.intersection(inputs), 'duplicate or spent UTXO')
    award = state['moe3-award']
    data = decode(award['viewJson'])
    settlement = state['getPalwSettlement']
    rewards = state['getPalwRewardVesting']
    require(award['available'] is True and award['found'] is True and uint(award['nowDaa'])
            and award['nowDaa'] == next_read_daa(row)
            and data['kind'] == 'palwMoe3Award' and data['selectedBlock'] == row['sink'] and data['claim'] == claim
            and data['receipt'] is None and data['fundingOutput'] is None
            and settlement['available'] is True and settlement['sinkDaa'] == settlement['daaScore'] == row['daa']
            and settlement['settled'] is False and rewards['available'] is True and rewards['lockedSources'] == 0
            and rewards['outstandingSompi'] == '0', 'not the recorded pre-award checkpoint')
    require(canonical(state['committee']) == canonical(end['view']), 'changed committee')
    return dict(state, getUtxosByAddresses=dict(state['getUtxosByAddresses'], entries=sorted(entries, key=key)),
                getPalwAcceptanceReads=dict(reads, outpoints=sorted(reads['outpoints'], key=lambda x: x['outpoint'])))


def observations(folder, mode, anchor, end):
    count = {'restart': 8, 'sync': 4}[mode]
    profile, before, stop = (load(folder/name) for name in ('run.json', 'before.json', 'stopped.json'))
    build = profile['build']
    genesis = anchor['accepted']['genesis']
    require(profile['mode'] == mode and uint(profile['signers']) and profile['signers'] == 0 and profile['heartbeat'] is False
            and profile['genesis'] == genesis and profile['origin'] == anchor['originMs']
            and profile['profile']['paid-genesis-v2.borsh'] == anchor['manifest']
            and profile['profile']['generation.json'] == anchor['inputs']['generation.json']
            and build['commit'] == anchor['source']
            and {k: v['sha256'] for k, v in build['outputs'].items()} == anchor['binaries'], 'wrong probe identity')
    require(canonical(stop['exits']) == canonical([0]*count) and stop['issues'] == [] and stop['clockUnchanged'] is True
            and stop['originalUnchanged'] is True, 'incomplete stop or changed source')
    ids = before['ids']
    require(len(ids) == len(set(ids)) == len(before['samples']) == count and all(isinstance(k, str) and k for k in ids), 'incomplete fleet')
    after = load(folder/'synced.json') if mode == 'sync' else before['samples']
    require(len(after) == count, 'missing observer')
    for i, peer in enumerate(ids):
        data = load(folder/f'snapshot-{i+1}.json')
        epoch, synced, point, stable = before['samples'][i]
        require(uint(epoch) and stable is True and data['peer'] == peer, 'unstable or replaced peer')
        if mode == 'sync' and i:
            require(point['blue'] == point['daa'] == 0 and point['sink'] == genesis and synced is False,
                    'not a fresh receiver')
            log = read(folder/f'logs/node-{i+1}.log', private=True)
            endpoint = f"127.0.0.1:{profile['ports'][0][0]}".encode()
            start = log.index(b'IBD started with peer '+endpoint+b'\n')
            log.index(b'IBD with peer '+endpoint+b' completed successfully', start)
        else:
            require(point == end['row'], 'wrong restart point')
        require(canonical(data['mark']) == canonical(after[i]) == canonical([epoch, True, end['row'], True]),
                'unstable post-Final observation')
        yield i+1, data


def final_clocks(proof, bodies):
    """The fold timestamps PublicFinalReceipt at inclusion, not at child observation."""
    edge = proof['accepted']['Final']
    parent = edge['parent']
    header = bodies[parent]['header']
    included = header['daaScore']
    accepted = edge['acceptingDaa']
    require(digest64(parent) and header['hash'] == parent and digest64(edge['acceptingBlock'])
            and parent != edge['acceptingBlock'] == proof['acceptingBlock']
            and uint(included) and uint(accepted) and uint(proof['daa'])
            and included <= accepted == proof['daa'], 'different Final edge or acceptance clock')
    return dict(finalDaa=included, acceptingDaa=accepted)


def final_receipt(rows, proof, bodies):
    """Table 212 uses PublicFinalReceipt, not the legacy claim-lifecycle view."""
    def payload(stage, tag):
        block = bodies[proof['accepted'][stage]['parent']]
        items = [bytes.fromhex(tx['payload']) for tx in block['transactions'][1:]]
        matches = [p for p in items if p.startswith(tag)]
        require(len(matches) == 1, 'missing or ambiguous stage carrier')
        return matches[0]

    claim = bytes.fromhex(proof['claim'])
    records = [(k[8:], v) for k, v in rows.items() if k.startswith(b'FOW1G14F') and v[:64] == claim]
    require(len(records) == 1, 'missing or ambiguous G14 Final')
    subject, value = records[0]
    clocks = final_clocks(proof, bodies)
    lot = payload('G14', b'G14LOT01')
    producer = payload('Original', b'FOW1PR01')[8:76]
    require(len(subject) == 64 and len(value) == 396 and len(lot) == 12522
            and lot[136:200] == claim and lot[200:264].hex() == proof['accepted']['Original']['parent']
            and value[64:128].hex() == proof['accepted']['G14']['parent']
            and value[128:192] == lot[520:584] and value[192:256] == lot[456:520]
            and value[256:324] == producer != lot[584:652]
            and int.from_bytes(value[388:], 'little') == clocks['finalDaa'], 'wrong approval, duty, miner or Final DAA')
    work = [(k[1:], v) for k, v in rows.items() if k.startswith(b'W') and len(k) == 65 and v[:64] == subject]
    require(len(work) == 1 and len(work[0][1]) == 72, 'missing or ambiguous Final work')
    return dict(subject=subject.hex(), work=work[0][0].hex(), settledAtFinal=int.from_bytes(work[0][1][64:], 'little'))


def committed(opening, proof, bodies, point):
    kernel, vesting = opening['proof'], opening['vesting']
    require(kernel['available'] is True and kernel['header']['hash'] == point['sink'], 'wrong commitment header')
    rows = read_committed_court_rows(SavedReplies(kernel, None),
                                     dict(block=point['sink'], parentStateRoot=point['parentRoot']))
    receipt = final_receipt(rows, proof, bodies)
    require(vesting['available'] is True and vesting['tipDaa'] == point['daa']
            and vesting['settledAnchors'] == receipt['settledAtFinal'], 'changed Final baseline')
    return dict(receipt, secondClockDepth=vesting['secondClockDepth'])


def compare(session, checkpoint, digest, restart, sync):
    anchor, end, points, bodies, inputs = reference(session, checkpoint, digest)
    proof = anchor['accepted']
    snapshots, openings = set(), set()
    require(read(restart/'original.json', private=True) == read(sync/'original.json', private=True),
            'different archived DB set')
    profiles = [load(folder/'run.json') for folder in (restart, sync)]
    require(all(profiles[0][k] == profiles[1][k] for k in ('clock', 'profile')), 'different clock or profile')
    for mode, folder in (('restart', restart), ('sync', sync)):
        for i, data in observations(folder, mode, anchor, end):
            blocks = check_blocks(data['blocks'], proof, points, bodies)
            state = financial_state(data['state'], end, proof['claim'], inputs)
            snapshots.add(sha(canonical(dict(blocks=blocks, state=state))))
            if mode == 'sync':
                check_chain(data['chain'], points, blocks)
                opening = load(folder/f'opening-{i}.json')
                receipt = committed(opening, proof, bodies, end['row'])
                openings.add(sha(canonical(opening)))
    require(len(snapshots) == len(openings) == 1, 'different recovered state or Final rows')
    return dict(claim=proof['claim'], selected=anchor['selected'], blue=proof['blue'], daa=proof['daa'],
                genesis=proof['genesis'], parentRoot=end['row']['parentRoot'], acceptedRoot=anchor['acceptedRoot'],
                snapshotSha256=snapshots.pop(), openingSha256=openings.pop(), final=receipt,
                standaloneRestarts=8, genesisReceivers=3, openingPeers=4, acceptanceBatches=len(points)-1,
                spentStageInputs=len(inputs), addressUtxos=len(state['getUtxosByAddresses']['entries']),
                awardObserved=False, settled=False, publicFinalVerified=False, qualification=False,
                resumeAuthorized=False, signingAuthorized=False, resubmitAuthorized=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for item in ('session', 'checkpoint', 'restart', 'sync'):
        parser.add_argument(item, type=Path)
    parser.add_argument('--digest', required=True)
    print(canonical(compare(**vars(parser.parse_args()))).decode())
