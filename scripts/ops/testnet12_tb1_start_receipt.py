"""Read-only RFC-0006 §9.6 start receipts on the selected private trial.

Called after successor_proposal and the direct-child transaction checks. Native
validation authenticates signatures. A header exposes its parent's state.
"""
from hashlib import sha3_512
from struct import pack, unpack_from

from paid_devnet_resume import read_committed_court_rows
from smol_admission_carriers import block
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_tb1_continuous_audit import check_votes
from testnet12_tb1_isolated_rules import isolated_id

ACTIVE = b'TB1/stage-capacity-active/v1'
CURRENT = b'TB1/common-handover-current/v1'
CAPACITY = b'TB1/stage-capacity/v1/'
HANDOVER = b'TB1/common-handover/v1/'
RIGHT = b'TB1RST01'
WINDOWS = ('normal_until_offset', 'from_offset', 'until_offset')


def identity(value):
    require(digest64(value), 'missing TB1 identity')
    return bytes.fromhex(value)


def phase_at(service, offsets, daa):
    """Use the start's inclusion DAA, even when its child crosses a cut."""
    a, b, c = offsets
    require(all(uint(v) for v in (service, a, b, c, daa)) and 0 < a <= b < c
            and uint(service+c), 'invalid restart bounds')
    if daa < service:
        return 'waiting'
    if daa < service+a:
        return 'normal'
    if daa < service+b:
        return 'gap'
    return 'recovery' if daa < service+c else 'expired'


def classify(service, offsets, daa):
    phase = phase_at(service, offsets, daa)
    require(phase in ('normal', 'recovery'), 'start outside either signed window')
    return phase


def activation_limits(prior, offsets, packet):
    """Read the selected certificate, never an extrapolated successor calendar."""
    info = prior['successor']
    service, end = info['serviceFromDaa'], info['serviceUntilExclusive']
    old_end = prior.get('exchangeUntilExclusiveDaa')
    phase_at(service, offsets, service)
    opening = packet[8:408]
    require(packet[:8] == b'TB1HCR01' and len(opening) == 400
            and sha3_512(b'MISAKA/TB1/common-role/rolling-schedule/v1'+opening).hexdigest() == info['derivedSchedule']
            and uint(end) and service < end and uint(old_end)
            and uint(prior.get('roleDeadlineExclusiveDaa')) and old_end >= prior['roleDeadlineExclusiveDaa']
            and opening[384:] == pack('<QQ', 0, end-service), 'unbound restart clock')
    rounds = [unpack_from('<8Q', opening, i*128) for i in range(3)]
    first = min(r[0] for r in rounds)
    release = min(r[6] for r in rounds)
    return dict(serviceFromDaa=service, serviceUntilExclusive=end, exchangeUntilExclusiveDaa=old_end,
                offsets=list(offsets), firstVssBlue=first, latestStartBlue=first-2 if first >= 2 else None,
                firstReleaseDaa=release, schedule=info['derivedSchedule'])


def activation_clock(limits, point):
    """Clock predicates only. No inference about transmission, signatures or capacity."""
    blue, daa = point['blue'], point['daa']
    phase = phase_at(limits['serviceFromDaa'], limits['offsets'], daa)
    require(uint(blue), 'invalid selected Blue')
    elapsed = []
    if limits['firstVssBlue']-blue < 2:
        elapsed.append('vss')
    if daa >= limits['firstReleaseDaa']:
        elapsed.append('release')
    if daa >= limits['serviceUntilExclusive']:
        elapsed.append('service')
    if phase == 'expired':
        elapsed.append('recovery')
    pending = daa < limits['exchangeUntilExclusiveDaa']
    return dict(blue=blue, daa=daa, phase=phase, elapsed=elapsed, priorPending=pending,
                clocksMatch=not pending and not elapsed and phase in ('normal', 'recovery'))


def active(rows):
    raw = rows[ACTIVE]
    require(len(raw) >= 4, 'truncated reservation index')
    n, = unpack_from('<I', raw)
    require(0 < n <= 65535 and len(raw) == 4+64*n, 'malformed active reservation index')
    ids = [raw[i:i+64] for i in range(4, len(raw), 64)]
    require(ids == sorted(set(ids)), 'repeated or unordered stage reservation')
    return set(ids)


def bindings(records, assignment):
    # CommonDutyKeyBinding::successor_key_commitment uses Borsh seat order,
    # distinct from the on-wire order. The outer statement binds assignment.
    keys, seats = {}, {}
    for record in records[:4]:
        raw = bytes.fromhex(record['payload'])
        require(len(raw) == 33964 and raw[:8] == b'TB1KEY02' and raw[72:136] == assignment
                and raw[268] < 4 and raw[268] not in keys, 'invalid successor binding')
        seat = raw[268]
        seats[seat] = raw[136:268]
        body = raw[8:72]+bytes([seat])+seats[seat]+raw[269:269+2592+3*64]
        keys[seat] = sha3_512(b'MISAKA/TB1/successor-duty-keys/v1'+body).digest()
    return tuple(b''.join(group[i] for i in range(4)) for group in (keys, seats))


def verify(native, prior, current, records, start_parent, states):
    before, certified, waiting, started = states
    info = prior['successor']
    cert, start = records[-2:]
    packet = bytes.fromhex(cert['payload'])
    check_votes(packet)
    votes = sum(1 << seat for seat in packet[408::4628])
    installed = native['tb1Generation']
    rules = installed['rules']
    offsets = tuple(rules['restart'][k] for k in WINDOWS)
    service = info['serviceFromDaa']
    phase = classify(service, offsets, start['daa'])
    bounds = activation_limits(prior, offsets, packet)
    activation = activation_clock(bounds, start)
    require(activation['clocksMatch'], 'insufficient selected start lead or unfinished duty')
    require(native['genesis'] == rules['genesis'] and installed['id'] == isolated_id(rules) == info['commitment']
            and info['assignment'] == current['assignment'] and info['authority'] == current['authority']
            and info['certificateBlock'] == cert['selectedBlock'] and current['startBlock'] == start['selectedBlock']
            and uint(current['generation']) and current['generation'] == prior['generation']+1
            and service+offsets[2] <= bounds['firstReleaseDaa'],
            'different restart rule, service, or authority')
    genesis = identity(native['genesis'])
    policy = identity(native['capacityPolicy'])
    source, target = identity(prior['assignment']), identity(current['assignment'])
    owner, successor = identity(prior['authority']), identity(current['authority'])
    old_round, new_round = identity(prior['roleRound']), identity(current['roleRound'])
    cert_id, start_id = identity(cert['selectedBlock']), identity(start['selectedBlock'])
    generation = pack('<Q', current['generation'])
    keys, seats = bindings(records, target)
    # The certificate is a length-prefixed Vec of Statement || TB1HCR01.
    retained = certified[b'TB1CCP01'+target]
    require(len(retained) == 4+848+len(packet), 'malformed retained predecessor certificate')
    statement = retained[4:852]
    deadline, = unpack_from('<Q', statement, 840)
    opening = packet[8:408]
    require(retained == pack('<I', 848+len(packet))+statement+packet
            and statement[:384] == genesis+policy+owner+source+old_round+target
            and any(statement[384:448]) and statement[448:712] == generation+keys
            and any(statement[712:776]) and statement[776:840] == identity(info['derivedSchedule'])
            and bytes.fromhex(start['payload']) == b'TB1CHO01'+old_round+opening
            and cert['daa'] < deadline <= min(prior['roleDeadlineExclusiveDaa'], service)
            and successor == sha3_512(b'MISAKA/TB1/common-duty/cohort-identity/v1'+statement).digest(),
            'unbound restart statement or changed start packet')
    key = sha3_512(b'MISAKA/TB1/selected-generation/start-once/v1'+genesis+source+statement[384:456]).digest()
    plan = certified[RIGHT+key]
    calendar = plan[192:256]
    limits = pack('<3Q', *offsets)
    prefix = target+successor+cert_id+calendar+limits+pack('<QQB', service, cert['daa'], votes)
    require(len(plan) == 369 and plan == prefix+bytes(72)
            and sha3_512(b'MISAKA/TB1/selected-generation/restart/v1'+calendar+limits).hexdigest() == installed['id'],
            'unmatched certified restart terms')
    immutable = {b'TB1CCP01'+target: retained, b'TB1COA01'+target: successor,
                 b'TB1CES01'+owner: target+successor+cert_id}
    require(not before.keys() & immutable.keys(), 'reissued successor authority')
    for i, rows in enumerate(states):
        rights = {k: v for k, v in rows.items() if k.startswith(RIGHT) and (k == RIGHT+key or v[:64] == target)}
        expected = plan if i < 3 else prefix+start_id+pack('<Q', start['daa'])
        require(rights == ({} if not i else {RIGHT+key: expected}) and rows[b'TB1COA01'+source] == owner
                and (not i or all(rows.get(k) == v for k, v in immutable.items())),
                'missing, repeated, or changed restart right')
        if i < 3:
            require(rows.get(CURRENT) == (None if prior['generation'] == 1 else old_round)
                    and CAPACITY+target not in rows and HANDOVER+new_round not in rows
                    and target not in active(rows), 'generation started before consumption')
    old, new = active(waiting), active(started)
    capacity = started[CAPACITY+target]
    receipt = started[HANDOVER+new_round]
    require(source in old and new-old == {target} and len(capacity) == 144+3*9*64
            and capacity[:144] == target+policy+pack('<QQ', start['blue'], start['daa'])
            and started[CURRENT] == new_round and len(receipt) == 264+512+528+400
            and receipt[:264] == generation+start_id+identity(start_parent)+old_round+target
            and any(receipt[264:328]) and receipt[328:392] == sha3_512(b'MISAKA/TB1/common-role/selected-roster/v1'+seats).digest()
            and receipt[392:712] == opening[:320] and any(receipt[712:776]) and opening[320:384] == bytes(64)
            and receipt[776:] == seats+opening, 'start not paired with reservation and selected handover')
    return dict(window=phase, activation=activation, consumptionKey=key.hex(), generation=current['generation'],
                authority=successor.hex(), assignment=target.hex(), voters=votes, serviceFromDaa=service,
                normalUntilExclusive=service+offsets[0], recoveryFromDaa=service+offsets[1],
                recoveryUntilExclusive=service+offsets[2], certifiedAt=cert['daa'], consumedAt=start['daa'],
                consumedBlock=start['selectedBlock'], signingAuthorized=False)


def read_start(peer, native, prior, current, records, cuts):
    """Recheck the four pinned headers, including during historical replay."""
    result, states, cache = [], [], {}
    for cut in cuts:
        key = cut['sink']
        if key not in cache:
            data = block(peer, key)
            h, v = data['header'], data['verboseData']
            root = h['palwStateRoot']
            require(h['hash'] == v['hash'] == key and v['isChainBlock'] is True and digest64(root)
                    and h['blueScore'] == cut['blue'] and h['daaScore'] == cut['daa']
                    and ('parent' not in cut or v['selectedParentHash'] == cut['parent']),
                    'restart boundary not selected')
            cache[key] = (root, read_committed_court_rows(peer, dict(block=key, parentStateRoot=root)))
        root, rows = cache[key]
        result.append(dict(block=key, parentStateRoot=root))
        states.append(rows)
    return dict(boundaries=result, **verify(native, prior, current, records, cuts[2]['parent'], states))


def boundaries(records, certificate_child, opening, point):
    """Four state boundaries, three distinct proofs for adjacent carriers."""
    cert, start = records[-2:]
    require(certificate_child['parent'] == cert['selectedBlock'] and point['parent'] == opening['sink']
            == start['selectedBlock'] and cert['blue'] < certificate_child['blue'] <= opening['blue'] < point['blue']
            and cert['daa'] <= certificate_child['daa'] <= opening['daa'] <= point['daa']
            and opening['daa'] == start['daa'] and opening['blue'] == start['blue']
            and ((certificate_child['blue'] == opening['blue']) == (certificate_child == opening))
            and ((certificate_child['sink'] == opening['sink']) == (certificate_child == opening)),
            'different certification or start acceptance')
    return [dict(sink=cert['selectedBlock'], blue=cert['blue'], daa=cert['daa']), certificate_child, opening, point]


def capture(fleet, prior, current, records, certificate_child, opening, point):
    cuts = boundaries(records, certificate_child, opening, point)
    replies = fleet._all(lambda p: read_start(p, fleet.after, prior, current, records, cuts))
    require(len(set(fleet.ids)) == len(replies) == 8 and replies.count(replies[0]) == 8
            and fleet.fleet(synced=True) == point, 'restart receipts or selected history differ')
    return dict(matchingPeers=8, **replies[0])


def six_starts(directory, pins, fleet, origin, consumed, terminal):
    """Join the running observer's six accepted starts. Never import prior-session pins."""
    from hashlib import sha256
    from testnet12_tb1_continuous_setup import decode, read
    from testnet12_tb1_continuous_audit import same_observation as same

    genesis = fleet.after['genesis']
    peers, epochs = list(fleet.ids), list(fleet.epochs)
    rules = fleet.after['tb1Generation']
    offsets = tuple(rules['rules']['restart'][k] for k in WINDOWS)
    require(digest64(genesis) and len(peers) == len(set(peers)) == len(epochs) == 8
            and all(isinstance(p, str) and p for p in peers)
            and all(uint(e) for e in epochs) and same(origin['generation'], 1)
            and same(origin['keysRegistered'], 4), 'wrong initial generation or observers')
    files = {}

    def load(number, kind):
        name = f'generation-{number}-{kind}.json'
        raw = read(directory/name, private=True)
        digest = sha256(raw).hexdigest()
        require(pins.get(name) == digest, 'changed start evidence '+name)
        files[name] = digest
        doc = decode(raw)
        require(doc['genesis'] == genesis and same(doc['peers'], peers) and same(doc['importEpochs'], epochs),
                'different start observer or epoch')
        return doc

    def duty(row):
        return tuple(row[k] for k in ('assignment', 'authority', 'roleRound', 'startBlock'))

    predecessor = duty(origin)
    require(all(map(digest64, predecessor)), 'invalid first duty')
    used = [{field} for field in predecessor]
    seen, steps = set(), []
    last_blue = last_daa = 0
    for number in range(2, 8):
        cert = load(number-1, 'certified')
        receipt = load(number, 'restart')
        opened = load(number, 'start')
        prior = cert['committee']['currentGeneration']
        incoming = opened['committee']['currentGeneration']
        successor = prior['successor']
        point, proof = opened['selected'], receipt['receipt']
        key = proof['consumptionKey']
        current = duty(incoming)
        require(same(prior['generation'], number-1) and duty(prior) == predecessor
                and same(incoming['generation'], number) and same(proof['generation'], number)
                and same(incoming['keysRegistered'], 4) and same(successor['keysRegistered'], 4)
                and all(digest64(value) and value not in previous for value, previous in zip(current, used, strict=True))
                and current[:2] == (successor['assignment'], successor['authority']) == (proof['assignment'], proof['authority'])
                and successor['commitment'] == rules['id'] and digest64(key) and key not in seen and key in consumed,
                'disconnected or repeated successor')
        records = opened['records']
        require(len(records) == 6 and same(point, receipt['selected']) and same(proof['matchingPeers'], 8)
                and proof['signingAuthorized'] is False and incoming['signingAuthorized'] is False,
                'incomplete successor observation')
        certificate, start = records[-2:]
        accepted = cert['acceptedAt']
        cuts = proof['boundaries']
        require([cut['block'] for cut in cuts] == [certificate['selectedBlock'], accepted['sink'], start['selectedBlock'], point['sink']]
                and all(digest64(cut['block']) and digest64(cut['parentStateRoot']) for cut in cuts)
                and successor['certificateBlock'] == certificate['selectedBlock'] == accepted['parent']
                and current[3] == start['selectedBlock'] == proof['consumedBlock'] == point['parent']
                and opened['committee']['selectedTip'] == point['sink'], 'different accepted start or certificate')
        clocks = (certificate, accepted, start, point)
        require(all(uint(row[field]) for row in clocks for field in ('blue', 'daa'))
                and last_blue < certificate['blue'] < accepted['blue'] <= start['blue'] < point['blue']
                and ((accepted['blue'] == start['blue']) == (accepted['sink'] == start['selectedBlock']))
                and (accepted['sink'] != start['selectedBlock'] or
                     (accepted['daa'] == start['daa'] and same(cuts[1], cuts[2])))
                and last_daa <= certificate['daa'] <= accepted['daa'] <= start['daa'] <= point['daa']
                and same(proof['certifiedAt'], certificate['daa']) and same(proof['consumedAt'], start['daa']),
                'non-contiguous start clocks')
        service = successor['serviceFromDaa']
        window = classify(service, offsets, start['daa'])
        bounds = activation_limits(prior, offsets, bytes.fromhex(certificate['payload']))
        activation = activation_clock(bounds, start)
        require(same(cert['activationLimits'], bounds) and same(proof['activation'], activation)
                and activation['clocksMatch'], 'inconsistent start clock evidence')
        require(same(proof['serviceFromDaa'], service) and proof['window'] == window
                and same([proof[k] for k in ('normalUntilExclusive', 'recoveryFromDaa', 'recoveryUntilExclusive')],
                         [service+n for n in offsets]), 'changed start window')
        steps.append(dict(generation=number, window=window, activation=activation, assignment=current[0], consumptionKey=key,
                          consumedBlock=current[3], consumedAt=start['daa'], acceptingChild=point['sink']))
        last_blue, last_daa = point['blue'], point['daa']
        for value, previous in zip(current, used, strict=True):
            previous.add(value)
        predecessor = current
        seen.add(key)
    require(same(point, terminal) and seen == consumed, 'different seventh start or rights')
    return dict(acceptedTransitions=steps, files=files, initialAssignment=origin['assignment'],
                recoveryGenerations=[s['generation'] for s in steps if s['window'] == 'recovery'],
                bftOutageVerified=False, paidWorkVerified=False, qualification=False, signingAuthorized=False)
