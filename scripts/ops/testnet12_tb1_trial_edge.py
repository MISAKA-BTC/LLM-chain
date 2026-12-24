"""Isolated carrier observations only. Native validation and child receipts remain mandatory."""
from hashlib import blake2b

from json import dumps
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_selected_carrier import raw


def decode(tx, *, with_quotes=False):
    data = raw(tx['payload'])
    pos = 8

    def take(n):
        nonlocal pos
        pos += n
        require(pos <= len(data), 'truncated edge carrier')
        return data[pos-n:pos]

    def number(n):
        return int.from_bytes(take(n), 'little')

    def identity():
        value = take(64).hex()
        require(digest64(value), 'empty edge identity')
        return value

    if data[:8] == b'TB1JRD03':
        require(len(data) == 72, 'wrong observed joint width')
        return dict(commitment=identity())
    require(data[:8] == b'TB1EBK01', 'unknown booking')
    parent = identity()
    take(96)  # Native ServiceTemplate, independently checked against generation rules.
    reserved = []

    def batch():
        owner, count = identity(), number(2)
        require(0 < count <= 16384, 'invalid reserved coin count')
        reserved.extend(f'{identity()}:{number(4)}' for _ in range(count))
        slots = number(2)
        require(0 < slots <= 16384, 'invalid duty count')
        take(88 * slots)
        return owner

    assignment = batch()
    role = len(reserved)
    mode = number(1)
    require(mode in (4, 5), 'expected scoped consistency booking')
    paid = None
    if mode == 5:
        take(192)
        paid = batch()
        require(paid != assignment, 'reused reservation owner')
    require(len(set(reserved)) == len(reserved) <= 16384, 'duplicate or excessive fee inputs')
    cap = number(8)
    payers, duties, seats = set(), set(), set()
    total, quotes = 0, []
    for i in range(len(reserved)):
        purpose, dealer, sender = take(3)
        require(purpose < 3 and dealer < 4 and sender < 4 and (purpose == 2) == (i < role),
                'wrong consistency duty')
        duties.add((purpose, dealer, sender))
        seats.add(sender)
        payers.add(identity())
        fee, change, _mass, limit = (number(8) for _ in range(4))
        require(0 < fee <= limit and change, 'invalid consistency quote')
        if with_quotes:
            quotes.append((purpose,dealer,sender,fee,change,_mass,limit))
        total += fee
    require(total <= cap and len(seats) == 1 and len(duties) == len(reserved) and number(2) == 1,
            'inconsistent sponsor scope')
    payer = blake2b(take(2592), key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
    take(4627)
    require(pos == len(data) and payers == {payer} and len(tx['outputs']) == 1
            and tx['outputs'][0]['scriptPublicKey'] == '000076c440' + payer + '88a6', 'different booking payer or frame')
    result = dict(parent=parent, assignment=assignment, paidOwner=paid, payer=payer, seat=next(iter(seats)), reserved=reserved)
    if with_quotes:
        result.update(quotes=quotes,cap=cap)
    return result


def snapshot(fleet, point, current, *, joint=False):
    from paid_devnet_resume import read_view
    key = point['sink'] + '/' + current['assignment']
    view = 'tb1-edge-joint' if joint else 'tb1-edge-status'
    rows = fleet._all(lambda peer: read_view(peer, view, key))
    require(len(rows) == 8 and len({dumps(r, sort_keys=True, allow_nan=False) for r in rows}) == 1 and fleet.fleet(synced=True) == point,
            'different booking observations')
    row = rows[0]
    require(row['point'] == point['sink'] and row['rulesId'] == fleet.after['tb1Generation']['id']
            and row['handover'] == current['startBlock'] and row['signingAuthorized'] is False
            and uint(row['generation']) and all(row[k] == current[k] for k in ('generation','authority','assignment'))
            and all(digest64(row[k]) for k in ('stateRoot','reservation','acceptingChild','handoverTransaction')),
            'different booking lineage')
    require(row['paidFailed'] is False or (row['paidFailed'] is True and row['paid'] is None and not joint),
            'inconsistent paid status')
    lanes = [row['role']]
    if row['paid'] is not None:
        lanes.extend(row['paid'][p] for p in ('exec', 'panel'))
    for lane in lanes:
        phases = lane['phases']
        present = [p for p in phases if p is not None]
        require(digest64(lane['round']) and len(phases) == 5 and phases[:len(present)] == present
                and all(digest64(p['block']) and digest64(p['parent']) and uint(p['blue']) and uint(p['daa'])
                        and p['blue'] <= point['blue'] and p['daa'] <= point['daa'] for p in present)
                and all(a['blue'] < b['blue'] and a['daa'] <= b['daa'] for a,b in zip(present, present[1:])),
                'invalid selected service cuts')
    candidate = row['jointCandidate']
    if joint:
        require(len(lanes) == 3 and all(lane['phases'][4] for lane in lanes[1:])
                and digest64(candidate['commitment']) and uint(candidate['blue']) and candidate['blue'] > point['blue']
                and uint(candidate['daa']) and candidate['daa'] == point['virtual'], 'unconfirmed joint preview')
    else:
        require(candidate is None, 'unexpected joint preview')
    return row


def review(fleet, before, seen):
    current = getattr(fleet, 'edge_current', None)
    require(not current or all(r['tag'] != 'TB1JRD02' for r in seen.values()), 'legacy joint on selected calendar')
    rows = [r for r in seen.values() if 'edge' in r]
    if not rows:
        return
    require(current and len(rows) == 1 and len(seen) == 1, 'ambiguous edge batch or missing successor')
    row = rows[0]
    edge = row['edge']
    if row['tag'] == 'TB1EBK01':
        require(edge['parent'] == before['sink'] and edge['assignment'] == current['assignment'],
                'stale booking')
        expected = getattr(fleet, 'edge_expected', None)
        if expected is not None:
            require(expected['assignment'] == current['assignment'] and expected['parent'] == before['sink']
                    and expected['inputs'] == row['inputs'] + edge['reserved']
                    and expected['payer'] == edge['payer'] and expected['seat'] == edge['seat']
                    and bool(edge['paidOwner']) == (current['generation'] in (5,6))
                    and expected.get('transactionId',row['transactionId']) == row['transactionId']
                    and expected.get('signedHash',row['signedHash']) == row['signedHash'],
                    'different sponsored booking original')
        if edge['paidOwner']:
            scope = fleet.after['genesis'] + current['assignment'] + current['authority']
            require(edge['paidOwner'] == blake2b(b'MISAKA/TB1/isolated-paid-owner/v1' + raw(scope)).hexdigest(),
                    'different paid owner')
        if expected is not None:
            expected.update(transactionId=row['transactionId'],signedHash=row['signedHash'])
    else:
        report = snapshot(fleet, before, current, joint=True)
        require(report['jointCandidate']['commitment'] == edge['commitment'], 'changed joint commitment')
        fleet.edge_joint = (row['transactionId'], report)


def check_joint(preview, block, joint, current, txid):
    expected_id, row = preview
    header, meta, candidate = block['header'], block['verboseData'], row['jointCandidate']
    txs = block['transactions'][1:]
    require(expected_id == txid and row['assignment'] == joint['plan'] == current['assignment']
            and joint['block'] == header['hash'] == meta['hash'] and joint['parent'] == meta['selectedParentHash'] == row['point']
            and candidate['blue'] == header['blueScore'] and candidate['daa'] == header['daaScore']
            and len(txs) == 1 and txs[0]['verboseData']['transactionId'] == txid
            and txs[0]['payload'] == b'TB1JRD03'.hex() + candidate['commitment'], 'different joint inclusion')
    for name in ('exec', 'panel'):
        lane, retained = row['paid'][name], joint[name]
        masks, ends = retained['holderMasks'], retained['ends']
        require(retained['round'] == lane['round'] and retained['cut'] == lane['phases'][4]['block']
                and len(masks) == len(ends) == 4 and all(uint(m) and m < 16 for m in masks)
                and sum(m.bit_count() >= 3 for m in masks) >= 3, 'different joint cuts or insufficient quorum')
        for mask, end in zip(masks, ends):
            require((end is None and mask == 0) or (isinstance(end, list) and len(end) == 2
                    and digest64(end[0]) and end[1] == lane['phases'][3]['block']), 'different consistent end')


def freeze_required(fleet, before):
    fleet.role_observation = None
    current = fleet.edge_current
    if fleet.edge_booked is None or current['stage'] != 'AwaitingRoleFreeze':
        return False
    require(fleet.edge_booked == current['assignment'], 'wrong booked generation')
    row = snapshot(fleet, before, current)
    next_role = row['nextRole']
    require(next_role is not None and uint(next_role['blue']) and next_role['blue'] > before['blue']
            and uint(next_role['daa']) and next_role['daa'] == before['virtual']
            and next_role['status'] in ('Pending', 'TimingOnly'), 'unavailable ROLE opportunity')
    fleet.role_observation = (before['sink'], row['assignment'], row['role'])
    return next_role['status'] == 'TimingOnly'
