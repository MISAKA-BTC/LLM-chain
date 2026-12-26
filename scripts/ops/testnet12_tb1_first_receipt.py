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
from testnet12_tb1_edge_worker.paid_observer import GROUPS, actor
from testnet12_tb1_trial_paid import CLOSE, initial_job_reference

ORDER = ('EXEC', 'Original', 'PANEL', 'G14', 'Final')


def reference(groups, stages, claim, *, through="Final"):
    """A selected block's ordering can differ from the original worker request."""
    required = ORDER[:ORDER.index(through)+1]
    require(set(groups) == set(stages) == set(required) and len(set(stages.values())) == len(required)
            and all(digest64(x) for x in stages.values())
            and (claim is None if through == 'EXEC' else digest64(claim)),
            'missing or aliased paid stage')
    common = None
    for name in required:
        packets = groups[name]
        tags = Counter(p[:8].decode('ascii') for p in packets)
        require(tags == Counter(GROUPS[name]), 'changed paid group')
        if name in ('EXEC', 'PANEL'):
            continue
        reference_tag = b'MOE2REF2' if name == 'Original' else b'MOE2REF1'
        raw, = (p for p in packets if p[:8] == reference_tag)
        ref = initial_job_reference(raw, claim, stages['EXEC'])
        if name == 'Original':
            common = ref
        require(common == ref, 'changed 232-byte job reference')
    if 'G14' not in required:
        return common
    # The private first-Job contract requires the G14 responsibility carrier.
    # These are structural checks. Acceptance and replay are separate observations.
    reply, = (p for p in groups['G14'] if p[:8] == b'TB1RPL01')
    lot, = (p for p in groups['G14'] if p[:8] == b'G14LOT01')
    require(len(reply) == 7227 and any(reply[2600:]) and len(lot) == 12522
            and lot[136:200] == common[:64] and lot[200:264].hex() == stages['Original']
            and lot[520:584].hex() == actor(reply[8:2600]) and lot[676:3268] == reply[8:2600]
            and all(any(lot[i:i+8]) for i in (652, 660, 668))
            and any(lot[3268:7895]) and any(lot[7895:]), 'unbound G14 responsibility')
    return common


def path_to_child(drive, first, child, read):
    """Use every request parent, including empty steps omitted by periodic views."""
    points = {child['blue']: child}
    seen = {child['sink']}
    while child['sink'] != first['sink']:
        key = child['parent']
        require(digest64(key) and key not in seen and len(seen) < 1024, 'cyclic or excessive path')
        prev = read(drive/f'request-{key}.json')['before']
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


def selected_view(sample, native, joint_block, initial=None):
    """Bind this saved observation to its own selected child, never to a later view."""
    require(isinstance(sample.get('view'), dict), 'missing selected committee observation')
    point, view = sample['row'], sample['view']
    gen = view['currentGeneration']
    require(view['kind'] == 'palwTb1Committee' and view['network'] == native['network']
            and digest64(point['sink']) and view['selectedTip'] == point['sink']
            and uint(view['nowDaa']) and view['nowDaa'] == point['daa']
            and uint(view['selectedTipBlueScore']) and view['selectedTipBlueScore'] == point['blue'],
            'different selected committee observation')
    # The isolated single-Job parent finishes in G1. Never take a new
    # assignment as authority over a previously accepted Job.
    require(isinstance(gen, dict) and uint(gen['generation']) and gen['generation'] == 1
            and all(digest64(gen[k]) for k in ('assignment', 'authority', 'startBlock', 'roleRound'))
            and gen['execWindow']['jointReadyBlock'] == joint_block
            and (initial is None or all(gen[k] == initial[k] for k in
                 ('assignment', 'authority', 'startBlock', 'roleRound', 'execWindow', 'roleDeadlineExclusiveDaa'))),
            'changed initial duty or Joint Ready')
    return gen


def review(session, *, joint_only=False, through=None, child_blue=None, read=fleet.progress.document):
    require((through is None and child_blue is None)
            or (not joint_only and through in ORDER and uint(child_blue)), 'ambiguous receipt boundary')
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
    gen = selected_view(view, native, parent)
    require(view['row'] == start, 'Joint Ready differs from selected duty')
    end = start
    if through is not None:
        sample = read(drive/f'view-{child_blue}.json')
        selected_view(sample, native, parent, gen)
        end = sample['row']
        require(end['blue'] == child_blue and child_blue > start['blue'], 'wrong accepting child')
    elif not joint_only:
        proof = read(drive/'first-final-receipt.json')
        require(proof['scope'] == 'isolatedSelectedReceipt' and proof['publicFinalVerified'] is False
                and proof['genesis'] == joint['genesis'] and proof['generation'] == 1
                and proof['assignment'] == gen['assignment'] and proof['matchingSyncedPeers'] == 8
                and proof['includedBlock'] == proof['stages']['Final'], 'different Final scope')
        matches = []
        for file in drive.glob('view-*.json'):
            sample = read(file)
            row = sample['row']
            if row['sink'] == proof['acceptingBlock']:
                selected_view(sample, native, parent, gen)
                require(file.name == f"view-{row['blue']}.json", 'wrong Final observation path')
                matches.append(row)
        require(len(matches) == 1 and matches[0]['parent'] == proof['includedBlock']
                and matches[0]['daa'] == proof['acceptingDaa'], 'unconfirmed Final acceptance')
        end = matches[0]
    before = read(drive/f"request-{joint['joint']['parent']}.json")['before']
    points = path_to_child(drive, before, end, read)
    require(points.get(start['blue']) == start and before['sink'] == joint['joint']['parent']
            and digest64(gen['assignment']), 'unrelated Final branch')
    packets = {}
    for blue, point in points.items():
        if point in (before, end) or point['transactions'] == 1:
            continue
        packets[blue] = (read(drive/f'body-{blue}.json'), read(drive/f'receipts-{blue}.json'))
    accepted = {}
    seen_joint = False
    paid = defaultdict(list)
    for point, tx, row, record, _ in ledger._accepted(points, packets, include_paid=True):
        if point['sink'] == parent and row['transactionId'] == joint['jointTxid']:
            require(row['tag'] in ('TB1JRD02', 'TB1JRD03') and record['receipt']['acceptingBlock'] == start['sink'],
                    'unconfirmed Joint Ready transaction')
            seen_joint = True
            accepted['JointReady'] = record['receipt']
        if row['tag'] in fleet.PAID_TAGS:
            require(point['blue'] > start['blue'], 'premature paid transaction')
            if row['tag'] in CLOSE.values():
                name, = (k for k,v in CLOSE.items() if v == row['tag'])
                require(name not in accepted, 'duplicate paid stage')
                accepted[name] = record['receipt']
            paid[point['sink']].append(fleet.carrier.raw(tx['payload']))
    require(seen_joint, 'missing Joint Ready transaction')
    result = dict(genesis=joint['genesis'], jointChild=start['sink'], blue=end['blue'], daa=end['daa'],
                  scope='retained private receipts only', publicFinalVerified=False,
                  replayVerified=False, signingAuthorized=False, stagesChecked=0)
    if through is not None:
        expected = ORDER[:ORDER.index(through)+1]
        ordered = [points[n]['sink'] for n in sorted(points) if points[n]['sink'] in paid]
        stages = {name:rec['parent'] for name,rec in accepted.items() if name != 'JointReady'}
        require(set(stages) == set(expected) and ordered == [stages[name] for name in expected]
                and accepted[through]['acceptingBlock'] == end['sink'], 'wrong paid prefix or unaccepted stage')
        claim = None
        if 'Original' in stages:
            refs = [raw for raw in paid[stages['Original']] if raw.startswith(b'MOE2REF2')]
            require(len(refs) == 1, 'missing or ambiguous Original')
            claim = refs[0][8:72].hex()
        ref = reference({name:paid[k] for name,k in stages.items()}, stages, claim, through=through)
        result.update(claim=claim, reservation=ref[168:].hex() if ref else None,
                      stagesChecked=len(stages), acceptingBlock=end['sink'])
    elif not joint_only:
        stages = proof['stages']
        ordered = [points[n]['sink'] for n in sorted(points) if points[n]['sink'] in paid]
        require(ordered == [stages[name] for name in ORDER], 'missing, extra or reordered paid stage')
        ref = reference({name: paid[k] for name, k in stages.items()}, stages, proof['claim'])
        result.update(claim=proof['claim'], reservation=ref[168:].hex(),
                      stagesChecked=len(stages), acceptingBlock=end['sink'])
    result['accepted'] = accepted
    result['assignment'] = gen['assignment']
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('session', type=Path)
    parser.add_argument('--joint-only', action='store_true')
    args = parser.parse_args()
    print(json.dumps(review(args.session, joint_only=args.joint_only), indent=2))
