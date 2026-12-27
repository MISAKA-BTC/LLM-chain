"""Bounded G1 heartbeat follow-up for Panel and BFT allocations, without spending."""
from hashlib import sha256
import time

import testnet12_tb1_service_payments as services
from testnet12_public_fence_preflight import digest64, require
from testnet12_tb1_first_award import check_turn
from testnet12_tb1_trial_fleet import check_generation_clock
from testnet12_tb1_trial_progress import canonical, decode, issue_once, verify_child

FILE = 'first-service-delivery.json'
READS = {'getBlock', 'getVirtualChainFromBlock', 'getPalwStateProof',
         'getPalwAcceptanceReads', 'getPalwSettlement', 'getPalwFenceSchedule'}


class Reads:
    """Record one observer's replies. Offline, consume them in exact request order."""
    def __init__(self, peer, calls):
        self.peer, self.calls, self.index = peer, calls, 0

    def call(self, method, params):
        require(method in READS, 'unexpected service RPC')
        if self.peer is not None:
            reply = self.peer.call(method, params)
            self.calls.append([method, params, reply])
        else:
            require(self.index < len(self.calls), 'missing service reply')
            name, args, reply = self.calls[self.index]
            require(name == method and canonical(args) == canonical(params), 'different service query')
        self.index += 1
        return reply


def basis(directory, claim, observation, read_raw):
    def load(name, pin):
        raw = read_raw(directory/name)
        require(sha256(raw).hexdigest() == pin, 'changed service basis')
        return decode(raw)
    require(digest64(claim), 'invalid service claim')
    summary = load('first-award.json', observation['award']['sha256'])
    award = load(f'award-{claim}.json', summary['awardSha256'])
    require(award['claim'] == claim and summary['selected']['sink'] == award['acceptingBlock']
            and len(award['observers']) == len(set(award['observers'])) == 8, 'different service award')
    return summary, award


def header_at(peer, point):
    block = services.selected(peer, point['sink'])
    h, v = block['header'], block['verboseData']
    require((h['blueScore'], h['daaScore'], h['timestamp']) ==
            (point['blue'], point['daa'], point['timestamp']) and
            v['selectedParentHash'] == point['parent'] and len(v['transactionIds']) == 1
            and h['powAlgoId'] == point['algo'] == 8 and h['parentsByLevel'][0] == point['parents'],
            'different service heartbeat')
    return h


def schedule(peer, summary):
    """Only advance to the last original payee's batch, never wait for maturity."""
    point = summary['selected']
    initial = summary['terminal']['servicePayments']
    root, rows = services.queue(peer, header_at(peer, point))
    opening, = initial['openings']
    require(opening['accepting'] == point['sink'] and root == opening['after']
            and not initial['batches'] and not initial['outputs'], 'wrong initial service queue')
    ranks = {key: i//8 + 1 for i, key in enumerate(rows)}
    last = 0
    for item in initial['awaitingAcceptance']:
        key = services.payout_key(item['payload'])
        require(rows.get(key) == (item['payload'], item['creditSompi'] + item['carriedSompi']),
                'different pooled service balance')
        last = max(last, ranks[key])
    return last


def observe(peer, summary, award, children):
    require(schedule(peer, summary) == len(children), 'different service horizon')
    points = [summary['selected'], *children]
    for parent, child in zip(points, children):
        verify_child(parent, child)
        header_at(peer, child)
    result = services.payments(peer, points[-1], award)
    initial = summary['terminal']['servicePayments']
    allocated = list(result['outputs'].values()) + result['awaitingAcceptance']
    credits = [{k: item[k] for k in ('payload', 'creditSompi', 'carriedSompi')} for item in allocated]
    require(canonical(initial['plan']) == canonical(result['plan'])
            and canonical(initial['openings']) == canonical(result['openings'][:1])
            and sorted(map(canonical, credits)) == sorted(map(canonical, initial['awaitingAcceptance']))
            and [o['accepting'] for o in result['openings']] == [p['sink'] for p in points],
            'different initial credits or accepting children')
    result['age'] = services.coinbase_age(peer, points[-1], award['genesis'], result)
    require(canonical(result['age']['policy']) == canonical(summary['terminal']['serviceAge']['policy']),
            'different award age policy')
    return result


def verdict(raw, point, result):
    return dict(sha256=sha256(raw).hexdigest(), selected=point['sink'],
                allocatedOutputsPresent=result['allocatedOutputsPresent'],
                allocatedOutputsCovered=result['allocatedOutputsCovered'],
                bftHeldSompi=result['plan']['bftHeldSompi'],
                settlementVerified=False, signingAuthorized=False)


def follow(drive, observation, *, read_raw):
    session, fleet = drive.cuts, drive.fleet
    pair, owner = session.pair, session.owner
    tick, pace, deadline = drive.delivery_clock
    summary, award = basis(drive.path, pair.awards[1]['claim'], observation, read_raw)
    require(not hasattr(drive, 'delivery_only') and session.f is fleet and
            canonical(pair.awards[1]) == canonical(award), 'repeated or different service follow-up')
    drive.delivery_only = True

    def guard(point):
        drive.guard()
        session.guard()
        check_turn(session, point, drive.rounds.generation['generation'])
        require(time.monotonic() < deadline and session.complete and not drive.incomplete
                and drive.pending is None and not owner.pending and not pair.pending and pair.source is None
                and set(pair.awards) == set(pair.cuts) == set(pair.jobs) == {1}
                and 'Award' in pair.cuts[1].attempted and owner.count == observation['requests']
                and owner.total == summary['fees'] and owner.reserved == {'worker': 0, 'provider': 0}
                and list(fleet.ids) == award['observers'] and fleet.fleet(synced=True) == point
                and list(fleet.epochs) == [0]*8, 'expired or changed service observation')

    point = summary['selected']
    guard(point)
    limits = fleet._all(lambda peer: schedule(peer, summary))
    require(len(limits) == 8 and len(set(limits)) == 1, 'different initial service horizons')
    def advance(point):
        check_generation_clock(point, drive.rounds.committee)
        pace.before(drive.rounds, point, None, drive.guard, deadline)
        guard(point)
        drive.exchange_until = pace.opening_limit(1)
        drive.step(tick)
        child = drive.rounds.point
        verify_child(point, child)
        require(child['blue'] == point['blue'] + 1, 'skipped service heartbeat')
        check_generation_clock(child, drive.rounds.committee)
        guard(child)
        return child

    children = []
    for _ in range(limits[0]):
        point = advance(point)
        children.append(point)

    calls = []
    def reread(peer):
        reader = Reads(peer, calls) if peer is fleet.peers[0] else peer
        return observe(reader, summary, award, children)
    readings = fleet._all(reread)
    guard(point)
    require(calls and len(readings) == 8 and len(set(map(canonical, readings))) == 1,
            'different service delivery observations')
    record = dict(awardSha256=observation['award']['sha256'], observers=award['observers'],
                  children=children, requests=owner.count, fees=owner.total, calls=calls, result=readings[0])
    raw = canonical(record)
    require(len(raw) <= 64 << 20, 'oversize service evidence')
    issue_once(drive.path/FILE, record)
    from testnet12_tb1_first_maturity import follow as follow_age
    # The peer may reuse response objects. Continue only from immutable saved bytes.
    require(read_raw(drive.path/FILE) == raw, 'different stored service delivery')
    delivered = decode(raw)['result']
    key = verdict(raw, point, delivered)
    key['age'] = follow_age(drive, award, key, delivered, advance, guard)
    return key


def audit_delivery(directory, proof, observation, *, read_raw):
    summary, award = basis(directory, proof['claim'], observation, read_raw)
    raw = read_raw(directory/FILE)
    key = observation['serviceDelivery']
    require(sha256(raw).hexdigest() == key['sha256'], 'changed service archive')
    record = decode(raw)
    children = record['children']
    require(record['awardSha256'] == observation['award']['sha256']
            and record['observers'] == award['observers'] and record['requests'] == observation['requests']
            and record['fees'] == summary['fees'] and len(children) <= 128, 'wrong service binding')
    point = summary['selected']
    for child in children:
        require(child['blue'] == point['blue'] + 1, 'skipped service heartbeat')
        saved = decode(read_raw(directory/f"view-{child['blue']}.json"))
        require(canonical(child) == canonical(saved['row'])
                and saved['view']['currentGeneration']['generation'] == 1, 'changed service view')
        check_generation_clock(child, saved['view'])
        point = child
    reader = Reads(None, record['calls'])
    result = observe(reader, summary, award, children)
    require(reader.index == len(reader.calls) and canonical(result) == canonical(record['result'])
            and canonical(key) == canonical(dict(verdict(raw, point, result), age=key['age'])),
            'different service replay')
    from testnet12_tb1_first_maturity import audit as audit_age
    audit_age(directory, award, key, point, result, read_raw)
