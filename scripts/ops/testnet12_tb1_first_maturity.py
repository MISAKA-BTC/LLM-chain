"""First Job only. Reobserve paid coins at the worker's no-anchor age, without spending."""
from copy import deepcopy
from hashlib import sha256

from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_trial_fleet import check_generation_clock
from testnet12_tb1_trial_progress import canonical, decode, issue_once, verify_child
import testnet12_tb1_service_payments as services

FILE = 'first-service-age.json'


def reason(start, current, deadline):
    target = start['latestDaa']
    if target is None:
        return 'incomplete-delivery'
    if current['virtual'] >= target:
        return 'age-reached'
    if target >= deadline:
        return 'outside-first-role'
    return None


def read_at(peer, point, award, prior, policy):
    # Reopen each accepting child, including the earlier batches of a pooled payout.
    from testnet12_tb1_first_delivery import header_at
    header_at(peer, point)
    result = deepcopy(prior)
    batches = {}
    for batch in prior['batches']:
        key = batch['acceptingBlock']
        block = services.selected(peer, key)
        h = block['header']
        require(h['daaScore'] == batch['acceptingDaa'] and h['blueScore'] == batch['acceptingBlue']
                and block['verboseData']['selectedParentHash'] == batch['block']
                and h['blueScore'] <= point['blue'] and key not in batches, 'changed payment child')
        batches[key] = services.coverage(peer, point, h)
    services.read_outputs(peer, point, result['outputs'])
    for coin in result['outputs'].values():
        coin['covered'] = batches[coin['acceptingBlock']]['covered']
    age = services.coinbase_age(peer, point, award['genesis'], result)
    require(canonical(age['policy']) == canonical(policy), 'changed service age policy')
    present = bool(result['outputs']) and not prior['awaitingAcceptance'] and all(
        c['utxo']['present'] for c in result['outputs'].values())
    return dict(age=age, outputs=result['outputs'], coverage=batches, allocatedOutputsPresent=present,
                allocatedOutputsCovered=present and all(c['covered'] for c in result['outputs'].values()))


def same_cut(delivered, reading):
    # A second read of the same tip must not silently move an uncovered frontier.
    coverage = {b['acceptingBlock']: {k: v for k, v in b.items() if k not in ('block', 'firstOutput')}
                for b in delivered['batches']}
    require(canonical(reading['outputs']) == canonical(delivered['outputs'])
            and canonical(reading['age']) == canonical(delivered['age'])
            and canonical(reading['coverage']) == canonical(coverage), 'changed same-tip service reading')


def assess(delivered, reading, state):
    return dict(state=state, deliveredAt=delivered['selected'], selected=reading['age']['selected'],
                latestDaa=delivered['latestDaa'], virtualDaa=reading['age']['virtualDaa'],
                allPresentAndOldEnough=reading['age']['allPresentAndOldEnough'],
                allocatedOutputsCovered=reading['allocatedOutputsCovered'],
                settlementVerified=False, signingAuthorized=False)


def follow(drive, award, key, delivered, advance, guard):
    from testnet12_tb1_first_delivery import Reads
    fleet = drive.fleet
    start = delivered['age']
    point = drive.rounds.point
    deadline = drive.rounds.committee['currentGeneration']['roleDeadlineExclusiveDaa']
    require(uint(deadline) and start['selected'] == point['sink'] == key['selected'], 'wrong age start')
    children = []
    while (state := reason(start, point, deadline)) is None:
        point = advance(point)
        require(drive.rounds.committee['currentGeneration']['roleDeadlineExclusiveDaa'] == deadline,
                'changed service age deadline')
        children.append(point)
    calls = []
    def read(peer):
        reader = Reads(peer, calls) if peer is fleet.peers[0] else peer
        return read_at(reader, point, award, delivered, start['policy'])
    guard(point)
    rows = fleet._all(read)
    guard(point)
    require(calls and len(rows) == 8 and len(set(map(canonical, rows))) == 1, 'different age observations')
    if not children:
        same_cut(delivered, rows[0])
    record = dict(deliverySha256=key['sha256'], observers=award['observers'], deadline=deadline,
                  children=children, calls=calls, result=rows[0])
    raw = canonical(record)
    require(len(raw) <= 64 << 20, 'oversize service age evidence')
    issue_once(drive.path/FILE, record)
    return dict(assess(start, rows[0], state), sha256=sha256(raw).hexdigest())


def audit(directory, award, key, point, delivered, read_raw):
    from testnet12_tb1_first_delivery import Reads
    raw = read_raw(directory/FILE)
    require(sha256(raw).hexdigest() == key['age']['sha256'], 'changed service age archive')
    record = decode(raw)
    start = delivered['age']
    deadline = record['deadline']
    require(record['deliverySha256'] == key['sha256'] and record['observers'] == award['observers']
            and uint(deadline) and start['selected'] == key['selected'] == point['sink'], 'changed delivery binding')

    def check(row):
        view = decode(read_raw(directory/f"view-{row['blue']}.json"))
        current = view['view']['currentGeneration']
        require(canonical(view['row']) == canonical(row) and current['generation'] == 1
                and current['roleDeadlineExclusiveDaa'] == deadline, 'different service age view')
        check_generation_clock(row, view['view'])

    check(point)
    for child in record['children']:
        require(reason(start, point, deadline) is None and child['blue'] == point['blue'] + 1,
                'unexpected age heartbeat')
        verify_child(point, child)
        check(child)
        point = child
    state = reason(start, point, deadline)
    require(state is not None, 'incomplete age follow-up')
    reader = Reads(None, record['calls'])
    result = read_at(reader, point, award, delivered, start['policy'])
    if not record['children']:
        same_cut(delivered, result)
    expected = dict(assess(start, result, state), sha256=sha256(raw).hexdigest())
    require(reader.index == len(reader.calls) and canonical(result) == canonical(record['result'])
            and canonical(key['age']) == canonical(expected), 'different service age replay')
