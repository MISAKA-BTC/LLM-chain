"""Offline cross-check of the four-peer G1 startup journal. No signing or RPC."""
from collections import Counter
from hashlib import sha256
import json
import re

from protected_historical_clock import HEARTBEAT_INTERVAL_MS


def require(condition, message):
    if not condition:
        raise ValueError(message)


def same(a, b):
    return json.dumps(a, sort_keys=True, allow_nan=False) == json.dumps(b, sort_keys=True, allow_nan=False)


def number(value):
    return type(value) is int and 0 <= value < 2**64


def block(value):
    return isinstance(value, str) and re.fullmatch('[0-9a-f]{128}', value)


def heartbeat(parent, row):
    require(all(number(row[k]) for k in ('blue', 'daa', 'virtual', 'timestamp', 'transactions', 'algo'))
            and row['transactions'] == 1 and row['algo'] == 8 and block(row['parentRoot'])
            and block(row['sink']) and row['parent'] == parent['sink'] and row['parents'] == [parent['sink']]
            and row['blue'] == parent['blue'] + 1 <= 282
            and row['daa'] == parent['virtual'] <= row['virtual'] <= 141, 'invalid startup child')


def replay(records, connected, native, intents, opening=None):
    """Only child records advance the observed selection. A repair may remain pending."""
    head, initial, *events = records
    peers = connected['peers']
    origin = connected['originMs']
    genesis = native['genesis']
    require(set(head) == {'genesis','commit','peers','originMs','rulesId','targetDaa','maxBlocks','stepsPerBlock',
                          'privateClock','publicMeasurement','whenNs','requestedMs'}
            and set(initial) == {'initial','importEpochs','whenNs','requestedMs'}
            and all(number(r[k]) for r in (head, initial) for k in ('requestedMs', 'whenNs'))
            and number(head['originMs']) and isinstance(peers, list)
            and len(peers) == len(set(peers)) == 4 and all(isinstance(p, str) and p for p in peers)
            and peers == head['peers'] and connected['signingAuthorized'] is connected['submitted'] is False
            and head['privateClock'] is True and head['publicMeasurement'] is False
            and block(genesis) and genesis == head['genesis'] == connected['genesis']
            and head['commit'] == native['build']['sourceCommit']
            and head['rulesId'] == native['tb1Generation']['id']
            and number(origin) and origin == head['originMs'] == head['requestedMs'] == initial['requestedMs']
            and same([head[k] for k in ('targetDaa', 'maxBlocks', 'stepsPerBlock')], [41, 100, 60])
            and same(initial['importEpochs'], [0]*4), 'wrong session')
    parent = initial['initial']
    require(parent['sink'] == genesis and same([parent[k] for k in ('blue', 'daa', 'virtual')], [0, 0, 0]),
            'wrong initial selection')
    seen, calls = {genesis}, set()
    completed, attempts = Counter(), Counter()
    checkpoint = None
    stamp, steps, clocks, repaired = origin, 0, 0, 0
    expected = None
    unchanged = 0
    pending = Counter()
    for row in events:
        tags = set(row) - {'requestedMs', 'whenNs'}
        require(number(row['whenNs']) and number(row['requestedMs']), 'invalid timing')
        if tags == {'clockAcknowledged', 'permittedParent', 'virtualDaa'}:
            stamp += HEARTBEAT_INTERVAL_MS
            steps += 1
            clocks += 1
            require(steps <= 60 and row['permittedParent'] == parent['sink']
                    and same([row['virtualDaa'], row['clockAcknowledged']], [parent['virtual'], 4]),
                    'invalid barrier')
        elif tags == {'startupAttempt'}:
            repair = row['startupAttempt']
            action = repair['action']
            require(action in ('relay', 'reconnect') and repair['genesis'] == genesis
                    and same(repair['parent'], parent) and repair['hub'] == peers[0]
                    and repair['leaf'] in peers[1:], 'invalid repair')
            name = f"startup-{action}-{parent['sink']}-{peers.index(repair['leaf'])}.json"
            require(name not in calls and same(intents.get(name), repair), 'missing or repeated repair intent')
            calls.add(name)
            observed = repair['observed']
            if not same(observed, parent):
                heartbeat(parent, observed)
                require(expected is None or same(expected, observed), 'conflicting observed child')
                expected = observed
            else:
                require(action == 'reconnect' and expected is None, 'invalid repair observation')
            attempts[action] += 1
            pending[action] += 1
        elif tags == {'child'}:
            child = row['child']
            heartbeat(parent, child)
            # The native permit is published *before* waiting for the next clock step.
            # Selection during this wait legitimately keeps the old requestedMs.
            require(child['sink'] not in seen and (expected is None or same(expected, child))
                    and (checkpoint or child['blue'] <= 100 and parent['daa'] < 41), 'unconfirmed child')
            unchanged += int(steps == 0)
            seen.add(child['sink'])
            repaired += bool(pending)
            completed.update(pending)
            pending.clear()
            parent, expected, steps = child, None, 0
        elif tags == {'final'}:
            final = row['final']
            require(not checkpoint and not steps and parent['daa'] == 41
                    and same(final['selected'], parent) and final['privateClock'] is True
                    and final['publicMeasurement'] is False
                    and same([final['blocks'], final['matchingSyncedPeers']], [parent['blue'], 4]),
                    'invalid premine checkpoint')
            checkpoint = parent
        else:
            raise ValueError('unexpected startup event')
        require(row['requestedMs'] == stamp, 'clock changed outside barrier')
    unused = set(intents) - calls
    if opening is not None:
        require(checkpoint and not steps and parent['blue'] == 282 and parent['virtual'] == 141
                and same(opening['point'], parent) and same([opening['sent'], opening['signatures']], [0, 0]),
                'unconfirmed opening')
    return dict(genesis=genesis, commit=head['commit'], selected=parent, barriers=clocks, childrenWithoutClockChange=unchanged,
                attempts=dict(attempts),
                followedBySelection=dict(completed), parentsWithRepairAndChild=repaired,
                pendingAttempts=dict(pending), unmatchedIntents=sorted(unused), pendingSteps=steps,
                premineConfirmed=checkpoint is not None, preminePoint=checkpoint, openingObserved=opening is not None, publicMeasurement=False)


def readback(root, trace):
    """Read a stopped session, recording the precise bytes used for diagnosis."""
    require(trace.parent == root/'run' and re.fullmatch(r'progress-[0-9]+\.jsonl', trace.name), 'wrong journal')
    files, cache = {}, {}

    def load(path):
        if path in cache:
            return cache[path]
        require(path.resolve(strict=True) == path and path.is_file(), 'indirect evidence path')
        data = path.read_bytes()
        files[str(path.relative_to(root))] = sha256(data).hexdigest()
        cache[path] = data
        return data

    def unique(pairs):
        result = dict(pairs)
        require(len(result) == len(pairs), 'duplicate field')
        return result

    def decode(data):
        return json.loads(data, object_pairs_hook=unique)

    stopped = decode(load(root/'stopped.json'))
    require(same(stopped, dict(connected=True, exits=[0]*4)), 'unclean stop')
    raw = load(trace)
    require(raw.endswith(b'\n'), 'truncated record')
    intents = {p.name: decode(load(p)) for p in trace.parent.glob('startup-*.json')}
    opening = root/'opening.json'
    result = replay([decode(line) for line in raw.splitlines()], decode(load(root/'connected.json')),
                    decode(load(root/'after.json')), intents, decode(load(opening)) if opening.exists() else None)
    unspent = list(root.glob('unspent-*.json'))
    require(len(unspent) <= 1 and (not result['openingObserved'] or len(unspent) == 1), 'ambiguous premine')
    if unspent:
        from testnet12_tb1_isolated_holders import intact_premine
        before = decode(load(unspent[0]))
        wire = load(root/'paid-genesis-v2.borsh')
        allocation = intact_premine(wire, decode(load(root/'after.json')), before['rows'])
        for record, point in [(before, result['preminePoint'])] + (
                [(decode(load(opening))['observations'], result['selected'])] if result['openingObserved'] else []):
            cut = record['cut']
            require(point is not None and same(record['rows'], before['rows']) and same(cut['allocation'], allocation)
                    and record['submitted'] is record['signingAuthorized'] is False
                    and cut['submitted'] is cut['signingAuthorized'] is False
                    and cut['preparation'] == cut['recovery'] == 'absent' and cut['selected'] == point['sink']
                    and same([cut[k] for k in ('blue','daa','virtualDaa','matchingPeers')],
                             [point['blue'],point['daa'],point['virtual'],4]), 'unconfirmed premine allocation')
        result['verifiedAllocation'] = allocation
    return dict(result, files=files)
