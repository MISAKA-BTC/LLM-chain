"""Reconcile retained initial G14 carrier receipts on the private single-parent trial.

This reads only saved observations. It never certifies a replay, authenticates
a live peer, permits spending or reports public Final.
"""
from collections import Counter, defaultdict
from pathlib import Path
import argparse
import json

import testnet12_tb1_ready_ledger as ledger
import testnet12_tb1_trial_fleet as fleet
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_trial_paid import CLOSE, EXEC

ORDER = ('EXEC', 'Original', 'PANEL', 'G14', 'Final')


def reference(groups, stages, claim):
    """A selected block's ordering can differ from the original worker request."""
    require(set(groups) == set(stages) == set(ORDER) and len(set(stages.values())) == 5
            and all(digest64(x) for x in stages.values()) and digest64(claim),
            'missing or aliased paid stage')
    common = None
    for name in ORDER:
        packets = groups[name]
        tags = Counter(p[:8].decode('ascii') for p in packets)
        require(tags[CLOSE[name]] == 1, 'missing or duplicate stage action')
        if name == 'EXEC':
            require(set(tags) <= EXEC and tags['FOW1MP01'] > 0, 'missing EXEC payment')
            continue
        if name == 'PANEL':
            require(len(packets) == 1, 'foreign PANEL carrier')
            continue
        expected = {
            'Original': ['MOE2REF2', 'FOW1PR01'],
            'G14': ['MOE2REF1'],
            'Final': ['MOE2REF1', 'TB1QFW01'],
        }[name]
        optional = {'Original': 'G14SUP02', 'G14': 'G14LOT01'}.get(name)
        required = Counter([CLOSE[name], *expected])
        require(tags == required or (optional and tags == required + Counter([optional])),
                'changed paid group')
        raw, = (p for p in packets if p[:8] == expected[0].encode())
        require((len(raw) > 240 if name == 'Original' else len(raw) == 240)
                and raw[8:72].hex() == claim and raw[104:168].hex() == stages['EXEC']
                and digest64(raw[176:240].hex()), 'claim, EXEC or reservation mismatch')
        if name == 'Original':
            common = raw[8:240]
        require(common == raw[8:240], 'changed 232-byte job reference')
    return common


def path_to_child(drive, first, child):
    """Use every request parent, including empty steps omitted by periodic views."""
    points = {child['blue']: child}
    seen = {child['sink']}
    while child['sink'] != first['sink']:
        key = child['parent']
        require(digest64(key) and key not in seen and len(seen) < 1024, 'cyclic or excessive path')
        prev = fleet.progress.document(drive/f'request-{key}.json')['before']
        require(prev['sink'] == key and uint(prev['blue']) and prev['blue'] >= first['blue'],
                'missing selected request')
        fleet.progress.verify_child(prev, child, transactions=child['transactions'])
        points[prev['blue']] = prev
        seen.add(key)
        child = prev
    require(child == first, 'different first observation')
    require(all(uint(k) and digest64(p['sink']) and uint(p['transactions']) and p['transactions'] > 0
                for k,p in points.items()), 'malformed selected path')
    return points


def review(session, *, joint_only=False):
    read = fleet.progress.document
    run = session/'runtime'
    drive = run/'drive'
    native = read(session/'after.json')
    joint = read(drive/'generation-1-joint.json')
    peers = read(run/'active.json')['peers']
    require(native['network'] == 'devnet-1' and native['build']['privateIntegrationClock'] is True
            and joint['genesis'] == native['genesis'] and joint['peers'] == peers
            and len(peers) == len(set(peers)) == 8 and joint['importEpochs'] == [0]*8,
            'different private fleet or import')
    start = joint['selected']
    parent = joint['joint']['block']
    require(start['parent'] == parent and digest64(parent), 'wrong Joint Ready child')
    require(uint(start['blue']) and digest64(joint['joint']['parent']) and digest64(joint['jointTxid']),
            'invalid joint identifiers')
    view = read(drive/f"view-{start['blue']}.json")
    gen = view['view']['currentGeneration']
    require(view['row'] == start and view['view']['selectedTip'] == start['sink']
            and gen['generation'] == 1 and gen['execWindow']['jointReadyBlock'] == parent,
            'Joint Ready differs from selected duty')
    end = start
    if not joint_only:
        proof = read(drive/'first-final-receipt.json')
        require(proof['scope'] == 'isolatedSelectedReceipt' and proof['publicFinalVerified'] is False
                and proof['genesis'] == joint['genesis'] and proof['generation'] == 1
                and proof['assignment'] == gen['assignment'] and proof['matchingSyncedPeers'] == 8
                and proof['includedBlock'] == proof['stages']['Final'], 'different Final scope')
        matches = []
        for file in drive.glob('view-*.json'):
            row = read(file)['row']
            if row['sink'] == proof['acceptingBlock']:
                matches.append(row)
        require(len(matches) == 1 and matches[0]['parent'] == proof['includedBlock']
                and matches[0]['daa'] == proof['acceptingDaa'], 'unconfirmed Final acceptance')
        end = matches[0]
    before = read(drive/f"request-{joint['joint']['parent']}.json")['before']
    points = path_to_child(drive, before, end)
    require(points.get(start['blue']) == start and before['sink'] == joint['joint']['parent']
            and digest64(gen['assignment']), 'unrelated Final branch')
    packets = {}
    for blue, point in points.items():
        if point in (before, end) or point['transactions'] == 1:
            continue
        packets[blue] = (read(drive/f'body-{blue}.json'), read(drive/f'receipts-{blue}.json'))
    seen_joint = False
    paid = defaultdict(list)
    for point, tx, row, record, _ in ledger._accepted(points, packets, include_paid=True):
        if point['sink'] == parent and row['transactionId'] == joint['jointTxid']:
            require(row['tag'] in ('TB1JRD02', 'TB1JRD03') and record['receipt']['acceptingBlock'] == start['sink'],
                    'unconfirmed Joint Ready transaction')
            seen_joint = True
        if row['tag'] in fleet.PAID_TAGS:
            require(point['blue'] > start['blue'], 'premature paid transaction')
            paid[point['sink']].append(fleet.carrier.raw(tx['payload']))
    require(seen_joint, 'missing Joint Ready transaction')
    result = dict(genesis=joint['genesis'], jointChild=start['sink'], blue=end['blue'], daa=end['daa'],
                  scope='retained private receipts only', publicFinalVerified=False,
                  replayVerified=False, signingAuthorized=False, stagesChecked=0)
    if not joint_only:
        stages = proof['stages']
        ordered = [points[n]['sink'] for n in sorted(points) if points[n]['sink'] in paid]
        require(ordered == [stages[name] for name in ORDER], 'missing, extra or reordered paid stage')
        ref = reference({name: paid[k] for name, k in stages.items()}, stages, proof['claim'])
        result.update(claim=proof['claim'], reservation=ref[168:].hex(),
                      stagesChecked=len(stages), acceptingBlock=end['sink'])
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session', type=Path)
    parser.add_argument('--joint-only', action='store_true')
    args = parser.parse_args()
    print(json.dumps(review(args.session, joint_only=args.joint_only), indent=2))
