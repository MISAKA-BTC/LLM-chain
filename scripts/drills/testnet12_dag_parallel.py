"""Offline diagnostics for one concurrent HEX64 GC2 cohort. Never grants acceptance.

Usage: python3 scripts/drills/testnet12_dag_parallel.py COHORT.json

See tests/test_testnet12_dag_parallel.py cohort() for the v1 export contract.
Retain raw miner starts (including misses), registered targets and snapshots,
Original openings, collector submission intervals, native admission results and
4-8 frozen native views. Each view projects the same effective SecurityParent
suffix to this cohort. Each step lists the effective side blocks in merged.
The rows join Original, native Final (its id differs from finalMarker), Court
confirmation, credited Work, award, exec-tx-budget and Court event records.
Use the registered 33-byte big-endian target as 66 lowercase hex digits.
Null means absent at the point. Missing keys or incomplete reads are errors.
A side block's ancestry alone is insufficient. A merge requires an effective
Original receipt at the accepting block and inclusion in its merged list.

The caller must independently establish export provenance, original target
authorization, exhaustive sampling, native validation and actor independence.
The export is not a new RPC. A CLI series or TX inventory alone is insufficient.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re

MAX_BYTES = 16 * 1024 * 1024
SIZES = (2, 4, 8, 16, 32)
STAGES = ('reserved', 'consumed', 'invalidated', 'expired', 'unreserved')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def rows(value, limit):
    require(isinstance(value, list) and len(value) <= limit, 'missing or oversized list')
    return value


def number(value, minimum=0):
    require(type(value) is int and minimum <= value < 2**64, 'invalid unsigned integer')
    return value


def digest(value, length=128):
    require(isinstance(value, str) and len(value) == length and re.fullmatch('[0-9a-f]+', value)
            and int(value, 16), 'invalid identifier')
    return value


def label(value):
    require(isinstance(value, str) and re.fullmatch(r'[a-zA-Z0-9._:-]{1,160}', value), 'invalid label')
    return value


def container_attempt_label(attempt):
    return hashlib.sha3_256(b'MISAKA/PALW/GC2/container-attempt-label/v1'
                            + bytes.fromhex(digest(attempt))).digest()


def work_ticket(row):
    # consensus/core/src/palw_qf1/hex64_terminal.rs::hex64_work_ticket
    counts = [number(n, 1) for n in rows(row['counts'], 4)]
    roots = rows(row['roots'], 4)
    require(len(counts) == len(roots) == 4 and counts[0]+counts[1] == counts[3], 'invalid HEX64 counts')
    h = hashlib.blake2b(digest_size=32, key=b'MISAKA/PALW/TIR/hex64-work/ticket/v1')
    h.update(bytes.fromhex(digest(row['decoder'])))
    label_bytes = container_attempt_label(row['canonicalAttempt'])
    require(label_bytes.hex() == row['containerAttempt'], 'attempt label differs')
    h.update(label_bytes)
    for count, root in zip(counts, roots):
        h.update(count.to_bytes(8, 'little'))
        h.update(bytes.fromhex(digest(root)))
    return h.hexdigest()


def job_identity(record):
    # Repeated job requests can have distinct EXEC reservations and owners.
    return (digest(record['miner']), digest(record['job']),
            digest(record['reservation']) if 'reservation' in record else None)


def anchor_timing(starts):
    """One monotonic clock. Repeated reservations and simultaneous slots cannot add cycles."""
    first = {}
    unknown = 0
    for anchor, ns in starts:
        if anchor is None:
            unknown += 1
            continue
        first[anchor] = min(ns, first.get(anchor, ns))
    ordered = sorted(first.items(), key=lambda item: (item[1], item[0]))
    intervals = [b-a for (_, a), (_, b) in zip(ordered, ordered[1:])]
    comparable = bool(intervals) and not unknown and min(intervals) > 0
    return dict(firstStarts=[dict(executionAnchor=anchor, startNs=ns) for anchor, ns in ordered],
                missingAnchors=unknown, intervalsNs=intervals, maxIntervalNs=max(intervals, default=None),
                within600Seconds=max(intervals) <= 600_000_000_000 if comparable else None)


def cadence(data, claims):
    miners = {digest(c['miner']) for c in claims}
    jobs, clocks, last, gaps = {}, {}, {}, {}
    anchors = {job_identity(c): c['executionAnchor'] for c in claims}
    by_miner = {m: [] for m in miners}
    for start in rows(data['starts'], 4096):
        miner, job = digest(start['miner']), job_identity(start)
        boot = label(start['bootId'])
        require(start['run'] == data['run'] and miner in miners and job not in jobs
                and start['clock'] == 'CLOCK_MONOTONIC' and clocks.setdefault(miner, boot) == boot,
                'mixed run, clock, boot or duplicate job')
        jobs[job] = miner
        ns = number(start['firstInferenceStartNs'], 1)
        anchor = anchors.get(job)
        if 'executionAnchor' in start:
            supplied = digest(start['executionAnchor'])
            require(anchor is None or supplied == anchor, 'inference belongs to another EXEC')
            anchor = supplied
        by_miner[miner].append((anchor, ns))
        if miner in last:
            require(ns >= last[miner], 'decreasing inference time')
            gaps.setdefault(miner, []).append(ns-last[miner])
        last[miner] = ns
    require(all(jobs.get(job_identity(c)) == c['miner'] for c in claims), 'unbound inference start')
    longest = max((max(g) for g in gaps.values()), default=None)
    per_anchor = {m: anchor_timing(by_miner[m]) for m in sorted(miners)}
    return dict(intervalsNs=gaps, maxIntervalNs=longest, unobservedMiners=sorted(miners-gaps.keys()),
                jobIntervalsWithin600Seconds=(longest <= 600_000_000_000 if miners == gaps.keys() else None),
                byExecutionAnchor=per_anchor,
                within600Seconds=(all(r['within600Seconds'] for r in per_anchor.values())
                                  if all(r['within600Seconds'] is not None for r in per_anchor.values()) else None))


def selected(data):
    nodes = rows(data['nodes'], 8)
    require(4 <= len(nodes) == len({label(n['node']) for n in nodes}), 'need 4-8 distinct peers')
    view = nodes[0]['view']
    for node in nodes:
        require(node['complete'] is True and all(node[key] == data[key] for key in
                ('run', 'genesis', 'profile', 'tip', 'daa')) and number(node['daa']) == data['daa'],
                'incomplete or mixed selection')
        require(json.dumps(node['view'], sort_keys=True) == json.dumps(view, sort_keys=True),
                'different effective histories or receipts')
    for key in ('effectiveOrderRoot', 'stateRoot', 'certifiedIndexRoot'):
        digest(view[key])
    parent, previous = digest(view['start']), 0
    heights, side = {parent: 0}, {}
    for i, step in enumerate(rows(view['path'], 16384), 1):
        block = digest(step['block'])
        require(step['securityParent'] == parent and block not in heights and block not in side
                and previous <= number(step['daa']), 'discontinuous or repeated selected block')
        heights[block] = i
        parent, previous = block, step['daa']
        for merged in rows(step['merged'], 180):
            require(digest(merged) not in heights and merged not in side, 'duplicate merge')
            side[merged] = block
    require(view['path'] and parent == data['tip'] and previous == number(data['daa']), 'wrong endpoint')
    return view, heights, side


def check_budget(b, final, daa):
    require(digest(b['budget']).endswith('ffff') and b['finalId'] == final['finalId']
            and type(b['provisional']) is bool and number(final['finalDaa']) <= number(b['issuedDaa']) <= daa
            and b['issuedDaa'] < number(b['expiryDaa'])
            and (not b['provisional'] or b['issuedDaa'] == final['finalDaa'])
            and number(b['issued']) in (100, 200, 300, 600)
            and sum(number(b[k]) for k in STAGES) == b['issued'], 'invalid EXEC_TX inventory')


def measure(data):
    require(data['schema'] == 'testnet12-dag-parallel-v1' and data['forced'] is False and data['manual'] is False
            and data['clockMode'] in ('normal', 'accelerated'), 'wrong schema or assisted run')
    label(data['run'])
    label(data['collectorBootId'])
    digest(data['sourceCommit'], 40)
    digest(data['genesis'])
    digest(data['profile'])
    size = number(data['size'])
    claims = rows(data['claims'], 32)
    require(size in SIZES and len(claims) == size, 'wrong offered size')
    for key in ('claim', 'workKey', 'canonicalAttempt', 'containerAttempt', 'ticket'):
        require(len({c[key] for c in claims}) == size, 'duplicate '+key)
    models = {digest(c['modelRoot']) for c in claims}
    model_classes = {}
    for claim in claims:
        if size == 4 or 'classId' in claim:
            key = digest(claim['classId'])
            require(model_classes.setdefault(key, claim['modelRoot']) == claim['modelRoot'],
                    'same model class with conflicting roots')
    anchors = {digest(c['executionAnchor']) for c in claims}
    require((size != 2 or len(anchors) == 1) and (size != 4 or (len(models) >= 2 and len(model_classes) >= 2)), 'wrong cohort')
    # All submissions must have been outstanding at one instant on one collector.
    overlap = min(number(c['completedNs'], 1) for c in claims)-max(number(c['submittedNs'], 1) for c in claims)
    require(overlap > 0 and all(c['collectorBootId'] == data['collectorBootId'] for c in claims),
            'no common submission interval')
    require(len({job_identity(c) for c in claims}) == size, 'same inference offered twice')
    targets, offered = {}, {}
    for c in claims:
        for key in ('claim', 'canonicalAttempt', 'workKey', 'snapshot'):
            digest(c[key])
        target = int(digest(c['target'], 66), 16)
        require(target < 2**256, 'invalid or unconditional target')
        require(c['forced'] is False and c['run'] == data['run'] and work_ticket(c) == c['ticket']
                and int(c['ticket'], 16) < target and
                targets.setdefault((c['snapshot'], c['modelRoot']), target) == target, 'ineligible Ticket')
        offered[c['claim']] = c
    timing = cadence(data, claims)
    view, heights, side = selected(data)
    seen = {}

    def unique(kind, value):
        values = seen.setdefault(kind, set())
        require(digest(value) not in values, 'duplicate '+kind)
        values.add(value)

    rejected, unresolved, finals, credited, confirmed, awards, budgets = [], [], [], [], [], [], []
    direct = merged = court_bytes = eligible_weight = credited_weight = confirmed_weight = 0
    final_merges = recarried = locked = issued = 0
    inventory = {k: 0 for k in STAGES}
    by_anchor = {}
    for row in rows(view['rows'], size):
        claim = row['claim']
        unique('claim', claim)
        c = offered[claim]
        require(row['point'] == data['tip'] and all(row[k] == c[k] for k in
                ('workKey', 'canonicalAttempt', 'modelRoot', 'executionAnchor', 'ticket', 'target', 'snapshot')),
                'mixed observation or registration')
        weight = (1 << 256) // int(c['target'], 16)
        eligible_weight += weight
        original, final, award, budget, auth, credit = (row[k] for k in
                ('original', 'final', 'award', 'budget', 'confirmation', 'credit'))
        events = rows(row['court'], 4096)
        if row['admission'] != 'accepted':
            require(row['admission'] in ('NoCapacity', 'unobserved') and not events
                    and all(x is None for x in (original, final, award, budget, auth, credit)),
                    'unaccepted Claim has effects')
            if row['admission'] == 'NoCapacity':
                unique('capacityReceipt', row['capacityReceipt'])
                rejected.append(claim)
            else:
                unresolved.append(claim)
            continue
        if original is None:
            require(not events and all(x is None for x in (final, award, budget, auth, credit)),
                    'effects without Original')
            continue
        block, accepting = original['originalBlock'], original['acceptingBlock']
        unique('primaryMarkerBlock', block)
        pos = heights[accepting]
        require(c['executionAnchor'] in heights and heights[c['executionAnchor']] < pos,
                'Original is outside its supporting history')
        require(pos and side.get(block, block) == accepting, 'Original outside effective fold')
        if block == accepting:
            direct += 1
        else:
            merged += 1
        for event in events:
            unique('courtEvent', event['id'])
            require(heights[event['block']] >= pos, 'Court before Original')
            court_bytes += number(event['bytes'], 1)
        if final is None:
            require(all(x is None for x in (award, budget, auth, credit)), 'effects without Final')
            continue
        unique('finalId', final['finalId'])
        unique('finalMarker', final['finalMarker'])
        source = final['sourceBlock']
        unique('primaryMarkerBlock', source)
        require(side.get(source, source) == final['finalBlock'], 'Final outside effective fold')
        final_merges += int(source != final['finalBlock'])
        retry = final.get('recarriage')
        if retry is not None:
            old = retry['previousBlock']
            unique('previousPublication', old)
            require(source == final['finalBlock'] and old not in heights and old not in side,
                    'recarriage is not a direct replacement')
            group = rows(retry['carrierTxIds'], 3)
            require(len({digest(t) for t in group}) == 3, 'incomplete or duplicate replay group')
            recarried += 1
        end = heights[final['finalBlock']]
        require(pos <= heights[final['g14Block']] <= end and number(final['finalDaa']) == view['path'][end-1]['daa'],
                'Final outside selected order')
        finals.append(claim)
        if award is not None:
            unique('awardBlock', award['awardBlock'])
            require(heights[award['awardBlock']] >= end and award['finalId'] == final['finalId']
                    and award['ticket'] == c['ticket'] and award['outcome'] == 'palw_awarded', 'unbound award')
            custody = award['rewardCustody']
            require(number(custody['awardDaa']) == view['path'][heights[award['awardBlock']]-1]['daa'],
                    'wrong award clock')
            if custody['custody'] == 'minimal-issued':
                require(credit is not None and 0 < number(custody['issuedSompi']) <= number(award['coinbase'], 1),
                        'unconfirmed or excessive issuance')
                issued += custody['issuedSompi']
            else:
                require(custody['custody'] == 'locked' and custody['spendable'] is False
                        and number(custody['fundedRewardSompi'], 1) == number(award['coinbase'], 1),
                        'reward missing or not locked at award')
                locked += award['coinbase']
            awards.append(claim)
        if budget is not None:
            check_budget(budget, final, data['daa'])
            unique('budget', budget['budget'])
            for k in inventory:
                inventory[k] += budget[k]
            budgets.append(claim)
        if auth is not None:
            unique('confirmation', auth['receipt'])
            require(auth['workKey'] == c['workKey'] and auth['finalId'] == final['finalId']
                    and heights[auth['block']] >= end, 'unbound confirmation')
            confirmed.append(claim)
            confirmed_weight += weight
        if credit is not None:
            require(auth is not None and credit['receipt'] == auth['receipt'] and credit['workKey'] == c['workKey']
                    and credit['executionAnchor'] == c['executionAnchor']
                    and heights[credit['block']] >= heights[auth['block']], 'credit without confirmed Work')
            credited.append(claim)
            credited_weight += weight
            anchor = c['executionAnchor']
            by_anchor[anchor] = by_anchor.get(anchor, 0) + weight
    require(len(view['rows']) == size, 'missing results')
    # This is only the cohort's contribution, never the full fork choice score.
    supported = sum(w for a, w in by_anchor.items() if a in heights)
    accepted = size-len(rejected)-len(unresolved)
    return dict(qualification=False, diagnosticOnly=True, run=data['run'], sourceCommit=data['sourceCommit'],
                genesis=data['genesis'], profile=data['profile'], tip=data['tip'], clockMode=data['clockMode'],
                offered=size, models=len(models), anchors=len(anchors), submissionOverlapNs=overlap,
                accepted=accepted, capacityRejected=rejected, unobserved=unresolved,
                finals=len(finals), finalPerOffered=len(finals)/size,
                finalPerAccepted=len(finals)/accepted if accepted else None,
                selectedDirect=direct, effectiveSideMerges=merged, effectiveFinalSideMerges=final_merges,
                reportedRecarriedFinals=recarried,
                finalMergePerFinal=final_merges/len(finals) if finals else None,
                effectiveOrderRoot=view['effectiveOrderRoot'], stateRoot=view['stateRoot'],
                certifiedIndexRoot=view['certifiedIndexRoot'],
                selectedCohortWeight=supported, creditedWeightByAnchor=by_anchor, lockedAtAwardSompi=locked, minimalIssuedSompi=issued, execTxSlots=inventory,
                dagMergePerAccepted=merged/accepted if accepted else None, effectivePerOffered=(direct+merged)/size,
                confirmedWorks=len(confirmed), creditedWorks=len(credited), offeredWeight=eligible_weight,
                confirmedWeight=confirmed_weight, creditedWeight=credited_weight,
                authenticatedWorkUtilization=credited_weight/confirmed_weight if confirmed_weight else None,
                creditedPerOfferedWeight=credited_weight/eligible_weight, awards=len(awards), budgets=len(budgets),
                missingBudget=sorted(set(finals)-set(budgets)),
                oneBudgetPerFinal=(len(budgets) == len(finals) if finals else None),
                courtEvents=len(seen.get('courtEvent', ())), courtBytes=court_bytes, cadence=timing)


def frozen_target(claim, state):
    """Check FrozenJobEconomicsV1 against the original, retained native target."""
    raw = bytes.fromhex(digest(claim['canonicalEconomicsHex'], 690*2))
    require(raw[:2] == b'\x01\x00' and hashlib.sha3_512(
        b'MISAKA/MinimalGC2/frozen-job-economics/v1'+raw).hexdigest() == digest(claim['economicsId']),
        'changed economic terms')
    ids = [digest(raw[i:i+64].hex()) for i in range(2, 514, 64)]
    require(ids[1] == state['profile'] and ids[3] == digest(claim['classId'])
            and ids[6] == state['snapshot'] == claim['snapshot'], 'wrong model, snapshot or FastFinal profile')
    ref, maximum, job = (int.from_bytes(raw[i:i+16], 'little') for i in (514, 530, 546))
    glob, cap, target = (int.from_bytes(raw[i:i+32], 'big') for i in (562, 594, 626))
    unit = int.from_bytes(raw[658:674], 'little')
    base, reserved = (int.from_bytes(raw[i:i+8], 'little') for i in (674, 682))
    require(0 < ref <= maximum and 0 < job <= maximum and unit > 0 and reserved == base*job//ref,
            'invalid Job reference or reward reservation')
    require(0 < target == min(cap, glob*ref//unit) and f'{target:066x}' == claim['target']
            and list(raw[562:594]) == state['globalTarget'], 'wrong natural target')


def verify_snapshots(data, rpc):
    snapshots = {}
    for c in data['claims']:
        key = digest(c['snapshot'])
        if key not in snapshots:
            reply = rpc.call('getPalwFenceSchedule', dict(view='natural-target-v1', key=data['tip']+'/'+key))
            require(reply['available'] is True and reply['found'] is True
                    and number(reply['nowDaa']) == data['daa'], 'target snapshot unavailable')
            record = json.loads(reply['viewJson'], object_pairs_hook=distinct)
            state = record['state']
            require(number(record['version']) == number(state['version']) == 1
                    and record['selectedBlock'] == data['tip'] and number(record['selectedDaa']) == data['daa']
                    and state['retainedSnapshot'] is True and state['snapshot'] == key
                    and number(state['acceptedDaa']) <= data['daa'] and digest(state['acceptedBlock'])
                    and all(number(n) < 256 for n in rows(state['globalTarget'], 32)),
                    'wrong snapshot history')
            snapshots[key] = state
        frozen_target(c, snapshots[key])
    return hashlib.sha256(json.dumps(snapshots, sort_keys=True).encode()).hexdigest()


def direct_parents(header):
    parents = rows(header['parentsByLevel'][0], 256)
    require(parents and len({digest(p) for p in parents}) == len(parents), 'invalid parent set')
    return parents


def merge_order(parent, header, past, read_side, declared=None):
    """Canonical side groups, including empty groups, within the observed suffix.

    Never assume an unknown parent predates the window. If the suffix and
    start's direct parents do not close the walk, extend the observation.
    """
    raw = direct_parents(header)
    require(parent in raw and parent in past, 'missing SecurityParent')
    pending = set(raw) - past
    dependencies, children = {}, {}
    while pending:
        block = pending.pop()
        require(len(dependencies) < 180 and (declared is None or block in declared),
                'undeclared side parent or incomplete history')
        parents = set(direct_parents(read_side(block))) - past
        dependencies[block] = parents
        for prev in parents:
            children.setdefault(prev, []).append(block)
            if prev not in dependencies:
                pending.add(prev)
    # GC2 uses hash bytes as a tie breaker among the currently ready nodes.
    import heapq
    ready = [block for block, deps in dependencies.items() if not deps]
    heapq.heapify(ready)
    result = []
    while ready:
        block = heapq.heappop(ready)
        result.append(block)
        for child in children.get(block, ()):
            dependencies[child].remove(block)
            if not dependencies[child]:
                heapq.heappush(ready, child)
    require(len(result) == len(dependencies), 'cyclic merge')
    return result


def verify_merge_order(row, header, past, read_side):
    claimed = rows(row['merged'], 180)
    expected = set(claimed)
    require(len(expected) == len(claimed) and not expected.intersection(past), 'repeated merge')
    require(merge_order(row['securityParent'], header, past, read_side, expected) == claimed,
            'unreachable or misordered side group')
    past.update(expected)
    past.add(row['block'])


def selection(rpc, tip, genesis):
    reply = rpc.call('getPalwFenceSchedule', dict(view='gc2-dag-selection-v1', key=tip))
    require(reply['available'] is True and reply['found'] is True, 'GC2 selection unavailable')
    view = json.loads(reply['viewJson'], object_pairs_hook=distinct)
    require(number(view['version']) == 1 and view['readOnly'] is True and view['tip'] == tip
            and view['genesis'] == genesis and number(view['daa']) == number(reply['nowDaa']),
            'different GC2 ledger')
    for key in ('profile', 'effectiveOrderRoot', 'certifiedIndexRoot', 'secureHead'):
        digest(view[key])
    if view['confirmedHead'] is not None:
        digest(view['confirmedHead'])
    require(isinstance(view['publication'], str) and re.fullmatch('[1-9][0-9]{0,19}', view['publication'])
            and number(int(view['publication']), 1), 'invalid local publication')
    return view


def capture_path(rpc, start, *, receipts=None, origins=None):
    """Read only the native GC2 ledger suffix. Never infer Final from ancestry."""
    from testnet12_tx_observations import block_read, read_generation, selected_acceptance
    generation = read_generation(rpc)
    _, tip, genesis, params = generation
    peer = label(rpc.call('getInfo')['p2pId'])
    published = selection(rpc, tip, genesis)
    cursor, chain, seen = tip, [], set()
    profile = root = None
    while cursor != start:
        require(cursor not in seen and len(chain) < 16384, 'cyclic history or start outside observation bound')
        seen.add(cursor)
        header = block_read(rpc, cursor)['header']
        require(header['version'] == 3, 'start must precede a GC2 suffix')
        ext = header['gc2Extension']
        if profile is None:
            profile = digest(ext['contractId'])
            root = digest(ext['orderedAcceptanceRoot'])
        require(ext['contractId'] == profile, 'mixed GC2 contracts')
        parent = digest(ext['securityParent'])
        chain.append((cursor, parent, number(header['daaScore']), direct_parents(header)))
        cursor = parent
    require(chain, 'empty history')
    past = {start, *direct_parents(block_read(rpc, start)['header'])}
    path = []
    def side(block):
        require(block not in seen, 'future selected block used as a side parent')
        h = block_read(rpc, block)['header']
        if h['version'] == 3:
            require(h['gc2Extension']['contractId'] == profile, 'side profile differs')
        return h
    for block, parent, daa, parents in reversed(chain):
        require(block not in past and (not path or path[-1]['daa'] <= daa), 'selected order changed')
        merged = merge_order(parent, dict(parentsByLevel=[parents]), past, side)
        past.update(merged)
        past.add(block)
        require(len(past) <= 32768, 'DAG observation bound exceeded')
        path.append(dict(block=block, securityParent=parent, daa=daa, merged=merged))
    accepted = selected_acceptance(rpc, [start]+[r['block'] for r in path], preserve_order=True)
    extra = {}
    if origins is not None:
        from testnet12_dag_sources import merge_sources
        extra['mergeSources'] = merge_sources(
            rpc, path, {r['acceptingBlockHash']: r['acceptedTransactionIds'] for r in accepted},
            lambda b: block_read(rpc, b, transactions=True), origins)
    require(selection(rpc, tip, genesis) == published and published['profile'] == profile
            and published['effectiveOrderRoot'] == root and published['daa'] == path[-1]['daa']
            and read_generation(rpc) == generation and rpc.call('getInfo')['p2pId'] == peer,
            'selection or node changed during collection')
    if receipts is not None:
        receipts.update((r['acceptingBlockHash'], r['acceptedTransactionIds']) for r in accepted)
    return dict(node=peer, params=params, genesis=genesis, profile=profile, tip=tip, daa=path[-1]['daa'],
                start=start, path=path, **extra, effectiveOrderRoot=root, certifiedIndexRoot=published['certifiedIndexRoot'],
                secureHead=published['secureHead'], confirmedHead=published['confirmedHead'],
                acceptanceSha256=hashlib.sha256(json.dumps(accepted, sort_keys=True).encode()).hexdigest())


def check_issuance(data, view, row, claim, body):
    award, proof = body['actualIssuance'], body['retainedSourceConfirmation']
    quote, custody = award['quote'], row['award']['rewardCustody']
    require(custody['custody'] == 'minimal-issued' and award['block'] == row['award']['awardBlock']
            and award['work'] == claim['workKey'] and award['reservation'] == body['original']['reservation']
            and quote['claim'] == claim['claim'] and number(quote['nominal_sompi']) == row['award']['coinbase']
            and number(quote['issued_sompi'], 1) == custody['issuedSompi']
            and quote['issued_sompi'] + number(quote['unissued_sompi']) == quote['nominal_sompi']
            and number(quote['panel_budget_sompi']) == quote['nominal_sompi']//20
            and number(quote['reimbursement_sompi']) == min(quote['panel_budget_sompi'], number(quote['paid_service_sompi']))
            and quote['unissued_sompi'] + quote['reimbursement_sompi'] == quote['panel_budget_sompi'],
            'native award, nominal amount or actual issuance differs')
    heights = {step['block']: i for i, step in enumerate(view['path'])}
    end = heights[row['final']['finalBlock']]
    issue = heights[award['block']]
    require(proof['complete'] is True and proof['monetaryConsumptionChecked'] is True
            and proof['profile'] == data['profile'] and proof['claim'] == claim['claim']
            and proof['issuanceDaa'] == str(custody['awardDaa'])
            and proof['selectedParent'] == award['source'] == view['path'][issue]['securityParent']
            and heights[body['ownCertification']['acceptedBlock']] < issue
            and proof['finalId'] == row['final']['finalId'] and proof['finalBlock'] == row['final']['finalBlock']
            and proof['ownWork'] == claim['workKey'] and proof['ownCertificate'] == body['ownCertification']['certificate'],
            'wrong retained issuance source')
    works, attempts, anchors = {claim['workKey']}, {claim['canonicalAttempt']}, set()
    total = 0
    for ref in rows(proof['confirmations'], 64):
        anchor = digest(ref['executionAnchor'])
        require(digest(ref['work']) not in works and digest(ref['attempt']) not in attempts
                and end < heights[anchor] < heights[ref['acceptedBlock']] < issue,
                'reused or non-successor confirmation')
        works.add(ref['work'])
        attempts.add(ref['attempt'])
        anchors.add(anchor)
        total += int.from_bytes(bytes.fromhex(digest(ref['weightLittleEndianHex'])), 'little')
    require(number(proof['count'], 1) == len(works)-1 and number(proof['depth'], 1) == len(anchors)
            and total == int.from_bytes(bytes.fromhex(digest(proof['totalWorkLittleEndianHex'])), 'little'),
            'inflated depth or confirmation weight')


def decimal(value):
    require(isinstance(value, str) and re.fullmatch(r'0|[1-9][0-9]{0,19}', value), 'invalid native integer')
    return number(int(value))


def cycle_inventory(state, lease_id, sequence):
    """The signed job bound is global per profile/sequence. Never infer free space from one lease."""
    lease = state['lease']
    maximum = decimal(lease['maxJobsPerCycle'])
    require(lease['id'] == digest(lease_id) and decimal(state['sequence']) == number(sequence)
            and decimal(lease['firstSequence']) <= sequence < decimal(lease['endSequenceExclusive'])
            and state['offersComplete'] is True and 0 < maximum <= number(state['rowLimit']) <= 64,
            'wrong lease, sequence or incomplete job collection')
    profile = digest(lease['profile'])
    offers = rows(state['offers'], maximum)
    ids = [digest(o['id']) for o in offers]
    # The RPC's job field is not StaticJobV1::id(). Distinct owners or
    # nonces can share that field. Native validation owns static Job uniqueness.
    require(ids == sorted(set(ids)) and all(digest(o['job']) for o in offers)
            and all(o['lease'] == lease_id and o['profile'] == profile and o['minimalReview'] is True
                    and decimal(o['sequence']) == sequence for o in offers), 'duplicate or foreign offer')
    occupancy = None
    if state.get('profileOffers') is not None:
        members = rows(state['profileOffers'], maximum)
        global_ids = [digest(r['id']) for r in members]
        require(global_ids == sorted(set(global_ids))
                and [r['id'] for r in members if digest(r['lease']) == lease_id] == ids,
                'profile-wide and lease offer indexes disagree')
        remaining = maximum-len(members)
        occupancy = dict(used=len(members), otherLeases=len(members)-len(ids),
                         unusedJobSlots=remaining, additionalSizesAboveRemaining=[n for n in SIZES if n > remaining],
                         admissionGuaranteed=False)
    queue, execution = state['queue'], state['exec']
    if queue is not None:
        require(ids and queue['offers'] == ids, 'frozen queue differs from collection')
    anchor, claims, slots, reservations = None, set(), [], set()
    if execution is not None:
        anchor = digest(execution['accepted']['block'])
        slots = rows(execution['slots'], maximum)
        require(queue is not None and state['ready'] and digest(execution['ready']) == state['ready']['id']
                and [s['offer'] for s in slots] == ids, 'EXEC lacks its frozen offers or Ready')
        for i, (slot, offer) in enumerate(zip(slots, offers)):
            phase = offer['phase']
            require(number(slot['slot']) == i == decimal(phase['slot']) and phase['kind'] == 'exec-bound'
                    and phase['close'] == anchor and digest(phase['reservation']) not in reservations,
                    'wrong EXEC order, reservation or anchor')
            reservations.add(phase['reservation'])
            if slot['claim'] is not None:
                require(digest(slot['claim']) not in claims, 'Claim is repeated across slots')
                claims.add(slot['claim'])
    else:
        require(all(o['phase']['kind'] in ('queued', 'unexecuted') for o in offers), 'bound Job without EXEC')
    return dict(lease=lease_id, sequence=sequence, fastProfile=profile, cycle=digest(state['cycle']),
                maxJobsPerCycle=maximum, profileOccupancy=occupancy, sizesAboveContractLimit=[n for n in SIZES if n > maximum],
                offers=len(ids), modelClasses=sorted({digest(o['class']) for o in offers}),
                frozen=queue is not None, executionAnchor=anchor, originals=len(claims),
                slots=[dict(s, job=o['job'], reservation=o['phase']['reservation'], modelClass=o['class'])
                       for s, o in zip(slots, offers)],
                slotCountWithoutOriginal=len(slots)-len(claims),
                cycleSha256=hashlib.sha256(json.dumps(state, sort_keys=True).encode()).hexdigest())


def capture_cycle(rpc, lease, sequence, *, outcomes=False, previous=None, final_mass=False, sources=False, profile_wide=False):
    from testnet12_tx_observations import read_generation
    generation = read_generation(rpc)
    _, tip, genesis, params = generation
    peer = label(rpc.call('getInfo')['p2pId'])
    published = selection(rpc, tip, genesis)

    def read_cycle(lease):
        kind = 'minimal-resident-cycle-v1'
        reply = rpc.call('getPalwFenceSchedule', dict(view=kind, key=f'{tip}/{lease}/{sequence}'))
        require(reply['available'] is True and reply['found'] is True and number(reply['nowDaa']) == published['daa']
                and len(reply['viewJson'].encode()) <= 512*1024, 'cycle unavailable or outside observation bound')
        record = json.loads(reply['viewJson'], object_pairs_hook=distinct)
        require(record['readOnly'] is True and record['found'] is True and number(record['version']) == 1
                and record['kind'] == kind and record['selectedBlock'] == tip and record['genesis'] == genesis
                and decimal(record['selectedDaa']) == published['daa'] and record['consensusParamsId'] == params,
                'foreign cycle receipt')
        inventory = cycle_inventory(record['state'], lease, sequence)
        return record, inventory

    record, inventory = read_cycle(lease)
    require(not final_mass or outcomes, 'Final mass requires selected outcomes')
    if profile_wide:
        require(previous is None, 'previous cycle is scoped to one lease')
        inventory = profile_inventory(record, inventory, read_cycle, rpc, published, outcomes, final_mass, sources)
    else:
        if previous is not None:
            require(outcomes and previous['diagnosticOnly'] is True and previous['qualification'] is False
                    and previous['params'] == params and previous['genesis'] == genesis
                    and previous['profile'] == published['profile']
                    and all(previous[k] == inventory[k] for k in ('lease', 'sequence', 'fastProfile', 'cycle', 'executionAnchor')),
                    'previous observation is from another cycle or profile')
        if outcomes:
            inventory['outcomes'] = cycle_outcomes(rpc, inventory, record, published, previous, final_mass, sources)
    require(selection(rpc, tip, genesis) == published and read_generation(rpc) == generation
            and rpc.call('getInfo')['p2pId'] == peer, 'selection or node changed during collection')
    return dict(node=peer, params=params, genesis=genesis, tip=tip, daa=published['daa'],
                stateRoot=digest(record['nativePostStateRoot']), profile=published['profile'],
                effectiveOrderRoot=published['effectiveOrderRoot'], certifiedIndexRoot=published['certifiedIndexRoot'],
                secureHead=published['secureHead'], confirmedHead=published['confirmedHead'], **inventory)


def profile_inventory(seed, first, read_cycle, rpc, published, outcomes, final_mass, sources):
    """Read only leases named by this sequence's bounded index, plus the seed lease."""
    index = seed['state'].get('profileOffers')
    require(index is not None, 'profile index unavailable')
    owners = sorted({first['lease']} | {entry['lease'] for entry in index})
    cycles, seen = [], {}
    for owner in owners:
        record, part = (seed, first) if owner == first['lease'] else read_cycle(owner)
        require(record['nativePostStateRoot'] == seed['nativePostStateRoot']
                and record['state'].get('profileOffers') == index
                and all(part[k] == first[k] for k in ('sequence', 'fastProfile', 'maxJobsPerCycle')),
                'profile changed during collection')
        unique_profile(seen, 'cycle', part['cycle'])
        if part['executionAnchor'] is not None:
            unique_profile(seen, 'EXEC close block', part['executionAnchor'])
        for slot in part['slots']:
            unique_profile(seen, 'reservation', slot['reservation'])
            if slot['claim'] is not None:
                unique_profile(seen, 'claim', slot['claim'])
        if outcomes:
            part['outcomes'] = cycle_outcomes(rpc, part, record, published, final_mass=final_mass,
                                              sources=sources, profile_seen=seen)
        cycles.append(part)
    used = sum(c['offers'] for c in cycles)
    require(used == len(index), 'missing profile offer')
    totals = dict(sequence=first['sequence'], fastProfile=first['fastProfile'], maxJobsPerCycle=first['maxJobsPerCycle'],
                  offers=used, unusedJobSlots=first['maxJobsPerCycle']-used, admissionGuaranteed=False,
                  modelClasses=sorted({m for c in cycles for m in c['modelClasses']}),
                  execSlots=sum(len(c['slots']) for c in cycles), originals=len(seen.get('claim', ())), cycles=cycles)
    if outcomes:
        # This inventory contains selected Original records only. Never turn
        # the number of leases, simultaneous Finals or anchors into depth.
        weights = {}
        for part in cycles:
            weight = part['outcomes']['certifiedWeightAtAnchor']
            if weight:
                anchor = part['executionAnchor']
                weights[anchor] = weights.get(anchor, 0) + weight
        totals['certifiedWeightByAnchor'] = weights
        for k in ('sideReferences', 'courtWindows', 'courtUnresolved', 'courtVerified', 'courtRefuted',
                  'finals', 'certifiedWorks', 'issuances', 'issuedSompi', 'budgets'):
            totals[k] = sum(c['outcomes'][k] for c in cycles)
        totals['execTxSlots'] = {k: sum(c['outcomes']['execTxSlots'][k] for c in cycles) for k in STAGES}
    return totals


def unique_profile(seen, kind, value):
    prior = seen.setdefault(kind, set())
    require(digest(value) not in prior, 'reused '+kind+' across profile')
    prior.add(value)


def court_observation(body, index, position):
    # FastCourt can terminate after a failed review without a confirmation receipt.
    # Require the exact terminal receipt whenever native work is counted.
    result = {}
    original = body['original']
    court, terminal = body.get('court'), body.get('courtTerminal')
    if court is not None:
        require(court['profile'] == body['offer']['profile'] and body['ownerWorkAdmissionPending'] is False
                and all(type(court[k]) is bool for k in ('noticed', 'unresolved', 'terminal')),
                'foreign Court observation')
        result['court'] = court
    if terminal is not None:
        window = body['publicWindow']
        require(court and court['terminal'] and number(terminal['version']) == 2
                and terminal['claim'] == window['claim'] == body['claim']
                and window['originalBlock'] == original['block']
                and terminal['profile'] == court['profile'] and index[terminal['block']] >= position
                and terminal['kind'] in ('ClosedVerified', 'ClosedRefuted')
                and decimal(window['openedMs']) < decimal(window['closedMs']) <= number(terminal['closedMs'])
                <= number(court['selectedMs']), 'wrong Court owner, clock or terminal')
        result['courtTerminal'] = terminal['kind']
    if body.get('ownCertification') is not None:
        require(result.get('courtTerminal') == 'ClosedVerified'
                and index[terminal['block']] <= index[body['ownCertification']['acceptedBlock']],
                'certification without verified Court closure')
    require((body['actualIssuance'] is None) == (body['retainedSourceConfirmation'] is None),
            'issuance and retained confirmation differ')
    return result


def cycle_outcomes(rpc, inventory, record, published, previous=None, final_mass=False, sources=False, *, profile_seen=None):
    """Inventory at a single publication. No inference about wins, re-carriage or side tx origin."""
    from testnet12_tx_observations import budget

    anchor = inventory['executionAnchor']
    tip, daa = published['tip'], published['daa']
    state = record['state']
    path, receipts = None, {}
    origins = {} if sources else None
    if inventory['originals'] or (sources and anchor is not None and anchor != tip):
        path = capture_path(rpc, anchor, receipts=receipts if previous is not None or final_mass else None,
                            origins=origins)
        require(all(path[key] == published[key] for key in ('tip', 'daa', 'genesis', 'profile',
                    'effectiveOrderRoot', 'certifiedIndexRoot', 'secureHead', 'confirmedHead'))
                and path['params'] == record['consensusParamsId'], 'mixed path and cycle')
    steps = path['path'] if path else []
    index = {step['block']: i for i, step in enumerate(steps)}
    sides = {side: i for i, step in enumerate(steps) for side in step['merged']}
    seen, results = {}, []

    def once(kind, value):
        prior = seen.setdefault(kind, set())
        require(digest(value) not in prior, 'reused '+kind+' across EXEC slots')
        prior.add(value)
        if profile_seen is not None:
            unique_profile(profile_seen, kind, value)
        return value

    for slot in inventory['slots']:
        i, key = slot['slot'], slot['claim']
        result = dict(slot=i, claim=key)
        results.append(result)
        if key is None:
            continue
        body = read_native_claim(rpc, tip, daa, published['genesis'], record['consensusParamsId'],
                                 record['nativePostStateRoot'], key)
        require(body is not None and body['lease'] == state['lease'] and body['offer'] == state['offers'][i],
                'EXEC slot lost its Claim, lease or offer')
        original = body['original']
        block = once('primary marker', original['block'])
        work = once('work', original['work'])
        position = index.get(block, sides.get(block))
        pending = body['ownerWorkAdmissionPending']
        require(position is not None and type(pending) is bool and original['executionAnchor'] == anchor
                and decimal(original['execSlot']) == i and original['reservation'] == slot['reservation']
                and (pending or original['model'] == slot['modelClass']), 'Original outside its EXEC slot')
        result.update(work=work, originalBlock=block, sideReference=block in sides, admissionPending=pending,
                      nativeSha256=hashlib.sha256(json.dumps(body, sort_keys=True).encode()).hexdigest())
        approval, final = body['dualApproval'], body['nativeFinal']
        cert, issuance = body.get('ownCertification'), body['actualIssuance']
        stock = budget(rpc, tip, daa, key)
        if not pending:
            result['registration'] = digest(original['registration'])
        result.update(court_observation(body, index, position))
        if approval is not None:
            point = approval['accepted']
            require(not pending and approval['work'] == work and index[point['block']] >= position
                    and decimal(point['daa']) == steps[index[point['block']]]['daa'], 'out-of-order dual approval')
            check_review_receipts(body, daa)
            result['approval'] = once('approval', approval['id'])
            for kind in ('allocations', 'approvalIds'):
                for identity in approval[kind]:
                    once(kind, identity)
        if final is None:
            require(cert is None and issuance is None and stock is None, 'cycle effects without Final')
            continue
        end = index[once('primary marker', final['block'])]
        require(approval is not None and end >= index[approval['accepted']['block']]
                and final['work'] == work and final['claim'] == key, 'Final not bound to approved work')
        result.update(finalId=once('Final', final['id']), finalBlock=final['block'], finalDaa=steps[end]['daa'])
        if stock is not None:
            check_budget(stock, result, daa)
            once('budget', stock['budget'])
            result['execTx'] = stock
        if cert is not None:
            attempt = once('attempt', cert['attempt'])
            result['attemptLabel'] = container_attempt_label(attempt).hex()
            weight = int.from_bytes(bytes.fromhex(digest(cert['weightLittleEndianHex'])), 'little')
            require(index[body['courtTerminal']['block']] >= end and cert['original'] == key and cert['originalBlock'] == block and cert['executionAnchor'] == anchor
                    and index[cert['acceptedBlock']] >= end and native_final_id(body, attempt) == final['id'],
                    'certification does not support this Final')
            result.update(certificate=once('certificate', cert['certificate']), certifiedWeight=weight)
        if issuance is not None:
            require(cert is not None, 'issuance without certification')
            paid = once('issuance block', issuance['block'])
            quote = issuance['quote']
            custody = dict(custody='minimal-issued', awardDaa=steps[index[paid]]['daa'], issuedSompi=quote['issued_sompi'])
            award = dict(awardBlock=paid, rewardCustody=custody, coinbase=quote['nominal_sompi'])
            check_issuance(published, path, dict(final=result, award=award),
                           dict(claim=key, workKey=work, canonicalAttempt=attempt), body)
            result.update(issuedSompi=custody['issuedSompi'], issuanceBlock=paid)
    comparison = {}
    if sources:
        comparison['mergeSources'] = path['mergeSources'] if path else None
    if final_mass:
        from testnet12_tx_observations import block_read
        comparison['finalMass'] = selected_final_mass(
            lambda b: block_read(rpc, b, transactions=True), inventory, results, steps, receipts, origins)
    if previous is not None:
        from testnet12_tx_observations import block_read
        comparison['recarriage'] = compare_carriers(
            lambda b: block_read(rpc, b, transactions=True), inventory, results, previous, steps, receipts, origins)
    return dict(slots=results, **comparison, acceptanceSha256=path['acceptanceSha256'] if path else None,
                sideReferences=sum(r.get('sideReference', False) for r in results),
                courtWindows=sum('court' in r for r in results),
                courtUnresolved=sum(r.get('court', {}).get('unresolved', False) for r in results),
                courtVerified=sum(r.get('courtTerminal') == 'ClosedVerified' for r in results),
                courtRefuted=sum(r.get('courtTerminal') == 'ClosedRefuted' for r in results),
                finals=len(seen.get('Final', ())), certifiedWorks=len(seen.get('certificate', ())),
                certifiedWeightAtAnchor=sum(r.get('certifiedWeight', 0) for r in results),
                issuances=len(seen.get('issuance block', ())), issuedSompi=sum(r.get('issuedSompi', 0) for r in results),
                budgets=len(seen.get('budget', ())),
                execTxSlots={k: sum(r['execTx'][k] for r in results if 'execTx' in r) for k in STAGES})


def check_review_receipts(body, final_daa):
    """Bind Minimal's two native allocations. Operator independence needs separate evidence."""
    from testnet_rfc_qualification import native_approval_parties, check_native_review_allocations
    parties = native_approval_parties(body)
    reviews = check_native_review_allocations(body, parties)
    require(reviews[0]['randomness']['commitment'] != reviews[1]['randomness']['commitment'],
            'duplicate draw commitment')

    accepted = body['dualApproval']['accepted']
    deadlines = set()
    for review in reviews:
        allocation = review['allocation']
        drawn, assigned = review['randomness']['accepted'], allocation['accepted']
        deadline = decimal(allocation['originalDeadlineDaa'])
        deadlines.add((deadline, decimal(allocation['originalDeadlineMs'])))
        require(decimal(drawn['blue']) < decimal(assigned['blue']) < decimal(accepted['blue'])
                and decimal(drawn['daa']) <= decimal(assigned['daa']) <= decimal(accepted['daa']) <= deadline
                and decimal(accepted['daa']) <= final_daa, 'allocation or replay outside original order')
    require(len(deadlines) == 1, 'conflicting original replay deadlines')


def native_final_id(body, attempt):
    # VerifiedMinimalFinalV1::id, including the private Final's Borsh field order.
    final = body['nativeFinal']
    keys = (body['claim'], body['offer']['profile'], body['original']['block'], body['original']['registration'],
            body['dualApproval']['id'], body['original']['work'], attempt, final['block'], final['subject'])
    encoded = b''.join(bytes.fromhex(digest(k)) for k in keys) + decimal(final['acceptedMs']).to_bytes(8, 'little')
    return hashlib.sha3_512(b'MISAKA/PALW/MinimalGC2/native-final-origin/v1' + encoded).hexdigest()


def read_native_claim(rpc, tip, daa, genesis, params, state_root, claim_id):
    kind = 'minimal-resident-claim-v1'
    reply = rpc.call('getPalwFenceSchedule', dict(view=kind, key=tip+'/'+claim_id))
    require(reply['available'] is True and number(reply['nowDaa']) == daa
            and len(reply['viewJson'].encode()) <= 512*1024, 'claim unavailable or oversized')
    record = json.loads(reply['viewJson'], object_pairs_hook=distinct)
    body = record['state']
    require(number(record['version']) == 1 and record['kind'] == kind and record['readOnly'] is True
            and record['selectedBlock'] == tip and record['selectedDaa'] == str(daa)
            and record['nativePostStateRoot'] == state_root and record['genesis'] == genesis
            and record['consensusParamsId'] == params and record['found'] is reply['found'] is (body is not None)
            and (body is None or body['claim'] == claim_id), 'native post-state or Original differs')
    return body


def check_native_claim(data, view, params, rpc, row, claim):
    body = read_native_claim(rpc, data['tip'], data['daa'], data['genesis'], params, view['stateRoot'], row['claim'])
    require((body is None) == (row['original'] is None), 'native post-state or Original differs')
    if body is None:
        return None
    origin, offer = body['original'], body['offer']
    require(body['claim'] == claim['claim'] and offer['job'] == claim['job'] and offer['class'] == claim['classId']
            and offer['minimalReview'] is True and offer['phase']['kind'] == 'exec-bound'
            and offer['phase']['slot'] == origin['execSlot'] and offer['phase']['reservation'] == origin['reservation']
            and origin['block'] == row['original']['originalBlock'] and origin['work'] == claim['workKey']
            and origin['executionAnchor'] == offer['phase']['close'] == claim['executionAnchor'],
            'native job, work or anchor differs')
    if 'reservation' in claim:
        require(claim['reservation'] == origin['reservation'], 'miner start differs from EXEC reservation')
    pending = body['ownerWorkAdmissionPending']
    require(type(pending) is bool, 'unknown work admission')
    if not pending:
        require(origin['model'] == claim['classId'] and origin['fourRoots'] == claim['roots'],
                'native model or roots differ')
    index = {step['block']: i for i, step in enumerate(view['path'])}
    court_observation(body, index, index[row['original']['acceptingBlock']])
    final, award, cert = body['nativeFinal'], body['actualIssuance'], body.get('ownCertification')
    require((final is None) == (row['final'] is None) and (award is None) == (row['award'] is None)
            and (cert is None) == (row['credit'] is None), 'missing or invented Final, issuance or credit')
    if final is not None:
        require(not pending and final['claim'] == claim['claim'] and final['work'] == claim['workKey']
                and final['id'] == row['final']['finalId'] and final['block'] == row['final']['finalBlock']
                and body['dualApproval']['work'] == claim['workKey'],
                'native Final lacks exact approved work')
        check_review_receipts(body, row['final']['finalDaa'])
        accepted = body['dualApproval']['accepted']
        require(accepted['block'] == row['final']['g14Block']
                and any(step['block'] == accepted['block'] and step['daa'] == decimal(accepted['daa'])
                        for step in view['path'])
                and final['subject'] == row['final']['finalMarker']
                and final['id'] == native_final_id(body, claim['canonicalAttempt']),
                'native approval block, Final marker or identifier differs')
    if award is not None:
        check_issuance(data, view, row, claim, body)
    if cert is not None:
        weight = (1 << 256) // int(claim['target'], 16)
        require(index[body['courtTerminal']['block']] >= index[final['block']]
                and cert['original'] == claim['claim'] and cert['originalBlock'] == origin['block']
                and cert['attempt'] == claim['canonicalAttempt'] and cert['executionAnchor'] == claim['executionAnchor']
                and cert['certificate'] == row['credit']['receipt'] and cert['acceptedBlock'] == row['credit']['block']
                and cert['weightLittleEndianHex'] == weight.to_bytes(64, 'little').hex(),
                'native certification differs')
    return body


def execution_reference(claim, origin):
    slot = origin['execSlot']
    require(isinstance(slot, str) and re.fullmatch(r'0|[1-9][0-9]{0,19}', slot), 'invalid EXEC slot')
    return (b'MOE2REF1'.hex() + digest(claim['claim']) + digest(claim['containerAttempt'], 64)
                + digest(claim['executionAnchor']) + number(int(slot)).to_bytes(8, 'big').hex()
                + digest(origin['reservation']))


def original_duty(payload, role, claim, origin):
    # fast_court_consent::DutyTermsV1 with the inner native carrier.
    tag, length = ((b'FOW1PR01', 8+68+4627), (b'G14SUP02', 8+68+32+4627+32+2*76+1))[role]
    inner = payload[12:12+length]
    terms = payload[12+length:-4627]
    require(len(terms) == 544 and int.from_bytes(payload[8:12], 'little') == length
            and inner.startswith(tag) and terms[:2] == b'\x01\x00' and terms[322] == role
            and terms[194:258].hex() == digest(origin['registration'])
            and terms[258:322].hex() == claim['claim'] and terms[387:455] == inner[8:76]
            and (role == 0 or terms[455:471] == inner[76:92])
            and terms[471:535] == hashlib.sha3_512(b'MISAKA/PALW/FastCourt/native-carrier/v1'+inner).digest()
            and int.from_bytes(terms[535:543], 'little') == 21_600_000 and terms[543] == 1,
            'wrong FastCourt Original duty or nested consent')
    return terms[2:194]


def check_original_group(members, claim, origin):
    """Check the four Original carriers against the selected native receipt.

    The node owns signature, registration-context and prompt validation.
    This read-only comparison identifies the exact signed work and slot.
    """
    require(len(members) == 4 and all(t['subnetworkId'] == '4b'+'00'*19 for t in members),
            'not a lifecycle Original group')
    payloads = {}
    for tx in members:
        raw = tx['payload']
        require(isinstance(raw, str) and len(raw) % 2 == 0 and re.fullmatch('[0-9a-f]+', raw),
                'malformed Original carrier')
        payload = bytes.fromhex(raw)
        payloads[payload[:8]] = payload
    ref = bytes.fromhex(execution_reference(claim, origin))
    context = payloads.get(b'MOE2REF2', b'')
    require(payloads.get(b'MOE2REF1') == ref or (len(context) > len(ref) and context[8:len(ref)] == ref[8:]),
            'wrong Original execution reference')
    require(original_duty(payloads.get(b'FCMSMIN1', b''), 0, claim, origin)
            == original_duty(payloads.get(b'FCMSSUP1', b''), 1, claim, origin), 'mixed FastCourt terms')
    body = (b''.join(number(n, 1).to_bytes(8, 'little') for n in claim['counts'])
            + bytes.fromhex(''.join(claim['roots']) + claim['ticket']))
    packet = payloads.get(b'TB1ORG01', b'')
    annex = packet[8+320+4627:]
    binding = (bytes.fromhex(claim['canonicalAttempt']+claim['workKey']+claim['claim'])
               + hashlib.sha3_512(b'MISAKA/PALW/GC2/original-body/v1'+body).digest())
    end = 8+322+4627
    require(packet[8:328] == body and annex[8:10] == b'\x01\x00' and annex[74:330] == binding
            and ((annex[:8] == b'MSKGC2O1' and len(annex) == end)
                 or (annex[:8] == b'MSKGC2O2' and len(annex) >= end+4
                     and len(annex) == end+4+4*int.from_bytes(annex[end:end+4], 'little'))),
            'Original body, Ticket or GC2 binding differs')


def check_final_group(members, claim, origin):
    """Match FinalPacketTerms::check_group and the GC2 Original's execution slot.

    A flat acceptance receipt can also contain ordinary payments. Never use a
    matching transfer or a different winner's group as evidence of this Final.
    """
    require(len(members) == 3 and all(t['subnetworkId'] == '4b'+'00'*19 for t in members),
            'not a lifecycle Final group')
    request, reference, disclosure = (t['payload'] for t in members)
    expected = execution_reference(claim, origin)
    # palw_tb1/qf1_work_carrier.rs, palw_qf1::{ROLES, CONTEXT, tir_court}
    limit = 4 + 65535 + 66 + 64*37 + 4*8192 + 256*1024
    require(request == b'FOW1FN01'.hex() and reference == expected
            and isinstance(disclosure, str) and disclosure.startswith(b'TB1QFW01'.hex())
            and 16 < len(disclosure) <= 16 + 2*limit and len(disclosure) % 2 == 0
            and re.fullmatch('[0-9a-f]+', disclosure), 'wrong Final request, execution reference or disclosure')


def check_recarriage(read, final, profile, next_block, observed, used, claim, origin, *, siblings=(), origins=None):
    retry = final['recarriage']
    group = retry['carrierTxIds']
    require(next_block is not None and group and all(tx in observed[next_block] and tx not in used for tx in group),
            'missing or reused selected replay receipt')
    # Flat receipts cannot distinguish another copy in a sibling.
    for side in siblings if origins is None else ():
        require(not any(tx['verboseData']['transactionId'] in group for tx in read(side)['transactions'][1:]),
                'ambiguous accepted Final source')
    copies = []
    parents = []
    for block in (retry['previousBlock'], final['finalBlock']):
        body = read(block)
        header = body['header']
        ext = header['gc2Extension']
        parent = digest(ext['securityParent'])
        require(header['version'] == 3 and ext['contractId'] == profile and parent in direct_parents(header),
                'wrong replay history')
        parents.append(parent)
        members, carriers = [], []
        for tx in body['transactions'][1:]:
            info = tx['verboseData']
            if info['transactionId'] not in group:
                continue
            require(info['blockHash'] == block and tx['inputs']
                    and all(re.fullmatch(r'(?:[0-9a-f]{2})+', i['signatureScript']) for i in tx['inputs']),
                    'missing signed group member')
            # Transaction ID alone need not commit to the input signatures.
            raw = {key: tx[key] for key in ('version', 'lockTime', 'subnetworkId', 'gas', 'payload', 'mass')}
            for key in ('inputs', 'outputs'):
                raw[key] = [{k: v for k, v in part.items() if k != 'verboseData'} for part in tx[key]]
            carriers.append(tx)
            members.append((info['transactionId'], digest(info['hash']), json.dumps(raw, sort_keys=True)))
        require([m[0] for m in members] == group, 'different member set or order')
        check_final_group(carriers, claim, origin)
        if block == final['finalBlock'] and siblings and origins is not None:
            require(all(origins[next_block][tx] == (block, witness) for tx, witness, _ in members),
                    'V2 replay came from another source')
        copies.append(members)
    require(parents[0] != parents[1] and copies[0] == copies[1], 'same parent or replaced signed transaction')
    used.update(group)


def final_group_identity(body, current, slot, anchor):
    carriers = [t for t in body['transactions'][1:] if t['subnetworkId'] == '4b'+'00'*19]
    require(len(carriers) == 3, 'ambiguous Final carrier group')
    ids = [digest(t['verboseData']['transactionId']) for t in carriers]
    require(len(set(ids)) == 3, 'duplicate Final transaction')
    start = len(b'MOE2REF1'.hex()) + 128
    attempt = digest(carriers[1]['payload'][start:start+64], 64)
    require(current.get('attemptLabel', attempt) == attempt, 'Final differs from certified attempt')
    claim = dict(claim=current['claim'], containerAttempt=attempt, executionAnchor=anchor)
    origin = dict(execSlot=str(number(slot['slot'])), reservation=slot['reservation'])
    check_final_group(carriers, claim, origin)
    return carriers, ids, claim, origin


def selected_final_mass(read, inventory, results, steps, receipts, origins=None):
    """Measure ordinary three-carrier Final bodies only after an unambiguous child receipt."""
    from testnet12_public_capacity import minimal_final_mass
    children = {step['securityParent']: step for step in steps}
    groups, waiting, spent, seen = [], [], set(), set()
    for slot, current in zip(inventory['slots'], results, strict=True):
        if 'finalBlock' not in current:
            continue
        block = current['finalBlock']
        require(current['claim'] == slot['claim'] and current['slot'] == slot['slot'], 'wrong Final slot')
        if block == steps[-1]['block']:
            waiting.append(current['claim'])
            continue
        child = children[block]
        carriers, ids, _, _ = final_group_identity(read(block), current, slot, inventory['executionAnchor'])
        require(seen.isdisjoint(ids) and [t for t in receipts[child['block']] if t in ids] == ids,
                'reused, missing or unordered Final receipt')
        seen.update(ids)
        if child['merged'] and origins is not None:
            require(all(origins[child['block']][txid] == (block, tx['verboseData']['hash'])
                        for txid, tx in zip(ids, carriers, strict=True)), 'V2 Final came from another source')
        for sibling in child['merged'] if origins is None else ():
            require(not any(t['verboseData']['transactionId'] in ids for t in read(sibling)['transactions'][1:]),
                    'ambiguous accepted Final source')
        compute = transient = storage = 0
        for tx in carriers:
            info = tx['verboseData']
            require(info['blockHash'] == block and len(tx['inputs']) == len(tx['outputs']) == 1,
                    'wrong Final block or payer shape')
            inp = tx['inputs'][0]
            point = inp['previousOutpoint']
            key = (digest(point['transactionId']), number(point['index']))
            require(key not in spent and key[1] < 2**32 and number(inp['sigOpCount']) == 1,
                    'duplicate Final fee source or wrong signature cost')
            spent.add(key)
            signature = inp['signatureScript']
            script = tx['outputs'][0]['scriptPublicKey']
            require(re.fullmatch('[0-9a-f]{14452}', signature)
                    and re.fullmatch('000076c440[0-9a-f]{128}88a6', script), 'unexpected holder script shape')
            size = 94 + 84 + len(signature)//2 + 18 + len(script)//2 - 2 + len(tx['payload'])//2
            charged = number(info['computeMass'])
            require(charged == size + 10*(len(script)//2) + 10000, 'RPC compute mass differs')
            compute += charged
            transient += size * 4
            storage += number(tx['mass'])
        tokens, rem = divmod(len(carriers[2]['payload']) - 16, 8)
        require(not rem and minimal_final_mass(tokens) == (compute, transient), 'unexpected Final disclosure or mass')
        groups.append(dict(claim=current['claim'], finalBlock=block, acceptingBlock=child['block'],
                           carrierTxIds=ids, carrierHashes=[digest(tx['verboseData']['hash']) for tx in carriers],
                           jobTokens=tokens, computeMass=compute,
                           transientMass=transient, declaredStorageMass=storage))
    return dict(groups=groups, awaitingChild=waiting)


def compare_carriers(read, inventory, results, previous, steps, receipts, origins=None):
    """Old capture supplies block locators only. Never credit a second Final."""
    old = {}
    for entry in rows(previous['outcomes']['slots'], 64):
        require(isinstance(entry, dict), 'invalid previous slot')
        if 'finalBlock' in entry:
            key = digest(entry['claim'])
            require(key not in old, 'duplicate previous Final')
            old[key] = entry
    positions = {step['block']: i for i, step in enumerate(steps)}
    used, confirmed, waiting = set(), [], []
    require(len(results) == len(inventory['slots']), 'incomplete slot observation')
    for slot, current in zip(inventory['slots'], results):
        key = current['claim']
        require(slot['claim'] == key and slot['slot'] == current['slot'], 'misaligned cycle receipt')
        if key not in old or 'finalBlock' not in current:
            continue
        prior = old[key]
        before, now = digest(prior['finalBlock']), digest(current['finalBlock'])
        if before == now:
            continue
        require(before not in positions and before != inventory['executionAnchor']
                and digest(prior['finalId']) != digest(current['finalId'])
                and all(prior[k] == current[k] for k in ('slot', 'work', 'approval', 'originalBlock', 'registration')),
                'previous Final does not refer to the same approved work')
        pos = positions[now]
        if pos + 1 == len(steps):
            waiting.append(key)
            continue
        child = steps[pos + 1]
        dest = child['block']
        require(child['securityParent'] == now, 'missing accepting child')
        body = read(now)
        _, ids, claim, origin = final_group_identity(body, current, slot, inventory['executionAnchor'])
        require([t for t in receipts[dest] if t in ids] == ids, 'missing or unordered carrier acceptance')
        require(prior.get('attemptLabel', claim['containerAttempt']) == claim['containerAttempt'],
                'old Final differs from certified attempt')
        retry = dict(previousBlock=before, carrierTxIds=ids)
        check_recarriage(lambda b: body if b == now else read(b), dict(finalBlock=now, recarriage=retry),
                         previous['profile'], dest, {dest: set(receipts[dest])}, used, claim, origin,
                         siblings=child['merged'], origins=origins)
        confirmed.append(dict(claim=key, finalBlock=now, acceptingBlock=dest, **retry))
    return dict(matchedSignedGroups=confirmed, awaitingChild=waiting,
                previousSelectionVerified=False)


def check_peer(data, rpc, *, sources=False):
    """Read the selected path, side-carriage IDs and native budgets at one frozen tip."""
    from testnet12_tx_observations import block_read, budget, read_generation, selected_acceptance

    generation = read_generation(rpc)
    _, tip, genesis, params = generation
    peer = rpc.call('getInfo')['p2pId']
    require(tip == data['tip'] and genesis == data['genesis'], 'peer on another tip or genesis')
    view = next((node['view'] for node in data['nodes'] if node['node'] == peer), None)
    require(view is not None, 'unknown peer')
    published = selection(rpc, tip, genesis)
    require(published['profile'] == data['profile'] and published['daa'] == data['daa']
            and published['effectiveOrderRoot'] == view['effectiveOrderRoot']
            and published['certifiedIndexRoot'] == view['certifiedIndexRoot'], 'published GC2 roots differ')
    snapshot_hash = verify_snapshots(data, rpc)
    path = [view['start']] + [row['block'] for row in view['path']]
    # The node concatenates groups and preserves the order of accepted
    # transaction indexes. Sorting would hide a divergent fold across peers.
    accepted = selected_acceptance(rpc, path, preserve_order=True)
    receipts = {row['acceptingBlockHash']: row['acceptedTransactionIds'] for row in accepted}
    observed = {block: set(ids) for block, ids in receipts.items()}
    past = {view['start'], *direct_parents(block_read(rpc, view['start'])['header'])}
    groups = {}
    def read_side(block):
        header = block_read(rpc, block)['header']
        if header['version'] == 3:
            require(header['gc2Extension']['contractId'] == data['profile'], 'side profile differs')
        return header

    for row in view['path']:
        header = block_read(rpc, row['block'])['header']
        ext = header['gc2Extension']
        require(header['version'] == 3 and header['daaScore'] == row['daa']
                and ext['securityParent'] == row['securityParent']
                and ext['contractId'] == data['profile'], 'native GC2 path differs')
        verify_merge_order(row, header, past, read_side)
        if row['merged']:
            groups[row['block']] = [row['securityParent'], *row['merged']]
        if row['block'] == tip:
            require(ext['orderedAcceptanceRoot'] == view['effectiveOrderRoot'], 'effective order differs')
    used = set()
    origins = {} if sources else None
    attribution = None
    if sources:
        from testnet12_dag_sources import merge_sources
        attribution = merge_sources(rpc, view['path'], receipts, lambda b: block_read(rpc, b, transactions=True), origins)
    carriers, side_groups = {}, {}
    claims = {c['claim']: c for c in data['claims']}
    children = dict(zip(path, path[1:]))
    replays = 0
    review_ids, allocations, approval_ids = set(), set(), set()
    slots, reservations = set(), set()
    native_hash = hashlib.sha256()
    for row in view['rows']:
        native = check_native_claim(data, view, params, rpc, row, claims[row['claim']])
        native_hash.update(hashlib.sha256(json.dumps(native, sort_keys=True).encode()).digest())
        if native is not None:
            origin = native['original']
            slot = (digest(origin['executionAnchor']), decimal(origin['execSlot']))
            require(slot not in slots and digest(origin['reservation']) not in reservations,
                    'EXEC slot or reservation reused across Claims')
            slots.add(slot)
            reservations.add(origin['reservation'])
        if row['final']:
            approval = native['dualApproval']
            for seen, values in ((review_ids, [approval['id']]), (allocations, approval['allocations']),
                                 (approval_ids, approval['approvalIds'])):
                require(seen.isdisjoint(values), 'replay evidence reused across Claims')
                seen.update(values)
        if row['final'] and row['final'].get('recarriage') is not None:
            selected = children.get(row['final']['finalBlock'])
            check_recarriage(lambda b: block_read(rpc, b, transactions=True), row['final'], data['profile'],
                             selected, observed, used, claims[row['claim']], native['original'],
                             siblings=groups.get(selected, ())[1:], origins=origins)
            ids = row['final']['recarriage']['carrierTxIds']
            require([t for t in receipts[selected] if t in ids] == ids, 'wrong selected replay order')
            replays += 1
        actual = budget(rpc, tip, data['daa'], row['claim'])
        expected = row['budget']
        require((actual is None) == (expected is None), 'budget presence differs')
        if actual is not None:
            keys = ('budget', 'finalId', 'provisional', 'issuedDaa', 'expiryDaa', 'issued', *STAGES)
            require(all(actual[k] == expected[k] for k in keys), 'native budget differs')
        for record, source_key, dest_key in ((row['original'], 'originalBlock', 'acceptingBlock'),
                                              (row['final'], 'sourceBlock', 'finalBlock')):
            if record is None or record[source_key] == record[dest_key]:
                continue
            # Input is supplied by the collector, never by an RPC URL in a file.
            # Crediting a side merge requires its full group in the source body
            # and every ID in the selected receipt. This is still not a native
            # Final or registration verifier.
            group = rows(record['carrierTxIds'], 256)
            require(group and len(set(group)) == len(group), 'empty or duplicate carrier IDs')
            dest = record[dest_key]
            check = check_final_group if source_key == 'sourceBlock' else check_original_group
            side_groups[record[source_key]] = (group, claims[row['claim']], native['original'], check)
            require(record[source_key] in groups.get(dest, [])[1:], 'carrier outside the verified merge')
            for tx in group:
                require(digest(tx) in observed[dest] and tx not in used, 'missing or reused effective carrier')
                used.add(tx)
                carriers.setdefault(dest, {})[tx] = record[source_key]
    # Resolve duplicate copies only with an independently checked V2 attribution.
    for dest, wanted in carriers.items():
        found = {}
        for block in groups[dest]:
            body = block_read(rpc, block, transactions=True)['transactions']
            if block in side_groups:
                ids, claim, origin, check = side_groups[block]
                members = [t for t in body[1:] if t['verboseData']['transactionId'] in ids]
                require([t['verboseData']['transactionId'] for t in members] == ids, 'missing source or misordered group')
                check(members, claim, origin)
            for tx in body[1:]:
                txid = tx['verboseData']['transactionId']
                if txid in wanted:
                    if origins is not None:
                        source, witness = origins[dest][txid]
                        if source != block:
                            continue
                        require(tx['verboseData']['hash'] == witness, 'changed accepted side witness')
                    require(txid not in found and block == wanted[txid], 'ambiguous carrier origin')
                    found[txid] = block
        require(found.keys() == wanted.keys(), 'missing source carrier')
        require([t for t in receipts[dest] if t in wanted] == list(found), 'wrong side acceptance order')
    require(selection(rpc, tip, genesis) == published and read_generation(rpc) == generation
            and rpc.call('getInfo')['p2pId'] == peer, 'selection or node changed during collection')
    return dict(node=peer, params=params, secureHead=published['secureHead'], confirmedHead=published['confirmedHead'],
                certifiedIndexRoot=published['certifiedIndexRoot'], checkedSideTransactions=sum(map(len, carriers.values())),
                checkedRecarriedFinals=replays, mergeSources=attribution, checkedDualApprovals=len(review_ids),
                checkedReplayAllocations=len(allocations), snapshotSha256=snapshot_hash,
                nativeClaimsSha256=native_hash.hexdigest(), checkedSideBlocks=sum(len(g)-1 for g in groups.values()),
                acceptanceSha256=hashlib.sha256(json.dumps(accepted, sort_keys=True).encode()).hexdigest())


def read_local_peers(ports, reader):
    from concurrent.futures import ThreadPoolExecutor
    from misaka_wrpc_json import WsRpc
    require(4 <= len(ports) == len(set(ports)) <= 8 and all(0 < p <= 65535 for p in ports),
            'one distinct local RPC port per peer required')

    def check(port):
        rpc = WsRpc('127.0.0.1', port)
        try:
            return reader(rpc)
        finally:
            rpc.close()

    with ThreadPoolExecutor(max_workers=len(ports)) as pool:
        result = list(pool.map(check, ports))
    require(len({r['node'] for r in result}) == len(ports), 'duplicate peer')
    return result


def capture_local_paths(start, ports, *, sources=False):
    digest(start)
    return capture_agreement(ports, lambda rpc: capture_path(rpc, start, origins={} if sources else None))


def capture_agreement(ports, read):
    result = read_local_peers(ports, read)
    peers = [r.pop('node') for r in result]
    require(all(r == result[0] for r in result), 'divergent native DAG path or ordered acceptance or cycle')
    return dict(qualification=False, diagnosticOnly=True, peers=peers, **result[0])


def check_local_peers(data, ports, *, sources=False):
    require(len(ports) == len(data['nodes']), 'missing local peer')
    result = read_local_peers(ports, lambda rpc: check_peer(data, rpc, sources=sources))
    require(all(r['mergeSources'] == result[0]['mergeSources'] for r in result), 'divergent merge sources')
    require(len({(r['params'], r['acceptanceSha256'], r['snapshotSha256'], r['nativeClaimsSha256'],
                  r['certifiedIndexRoot'], r['secureHead'], r['confirmedHead']) for r in result}) == 1,
            'duplicate peer or divergent native acceptance')
    return result


def distinct(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), 'duplicate JSON field')
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('file', type=Path, nargs='?')
    parser.add_argument('--capture-path', metavar='START', help='read GC2 path from 4-8 local peers, excluding START')
    parser.add_argument('--capture-miners', type=Path, help='read a stopped ordinary-workers directory, optionally with --capture-cycle')
    parser.add_argument('--merge-sources', action='store_true', help='check GC2 merge origins with V2 and source bodies')
    parser.add_argument('--final-mass', action='store_true', help='measure signed holder Final groups with child receipts')
    parser.add_argument('--previous-cycle', type=Path, help='locate old Final bodies from a previous --outcomes capture')
    parser.add_argument('--outcomes', action='store_true', help='join every EXEC slot to selected Claim receipts and budgets')
    parser.add_argument('--profile-wide', action='store_true', help='include every lease with offers in the same profile and sequence')
    parser.add_argument('--capture-cycle', nargs=2, metavar=('LEASE', 'SEQUENCE'),
                        help='check signed job limit, collected offers and actual EXEC slots on 4-8 peers')
    parser.add_argument('--rpc-port', type=int, action='append', help='repeat for every local wRPC peer')
    parser.add_argument('--fleet-review', type=Path,
                        help='measure six paid models from the same local miner recording')
    parser.add_argument('--fleet-capture', type=Path, action='append',
                        help='one six-model award summary, or repeat for four-peer pairs or minimal captures at one point')
    args = parser.parse_args()
    try:
        require(sum(x is not None for x in (args.file, args.capture_path, args.capture_cycle or args.capture_miners)) == 1,
                'specify a cohort file, --capture-path, --capture-cycle or --capture-miners')
        require(not args.profile_wide or (args.capture_cycle and not args.capture_miners and not args.previous_cycle),
                '--profile-wide requires --capture-cycle without single-lease miner or previous captures')
        require(not args.outcomes or args.capture_cycle, '--outcomes requires --capture-cycle')
        require(not args.final_mass or args.outcomes, '--final-mass requires --outcomes')
        require(not args.merge_sources or (args.rpc_port and (args.file or args.capture_path or args.outcomes)),
                '--merge-sources requires peers and a cohort, --capture-path or --outcomes')
        require(not args.fleet_capture or args.fleet_review, '--fleet-capture needs --fleet-review')
        fleet_plan = None
        if args.fleet_review is not None:
            require(args.capture_miners is not None, '--fleet-review needs --capture-miners')
            with args.fleet_review.open('rb') as f:
                raw_plan = f.read(MAX_BYTES + 1)
            require(len(raw_plan) <= MAX_BYTES, 'fleet review exceeds 16 MiB')
            fleet_plan = json.loads(raw_plan, object_pairs_hook=distinct)
            require(isinstance(fleet_plan, dict), 'invalid fleet review')
        def miner_report(cycle=None):
            report = stopped_miners(args.capture_miners, cycle, fleet_plan=fleet_plan)
            if fleet_plan is not None:
                from paid_fleet_slots import check_fleet_slots
                captures, digests = [], []
                remaining = MAX_BYTES
                for path in args.fleet_capture or []:
                    with path.open('rb') as f:
                        raw = f.read(remaining + 1)
                    remaining -= len(raw)
                    require(remaining >= 0, 'combined fleet captures exceed 16 MiB')
                    captures.append(json.loads(raw, object_pairs_hook=distinct))
                    digests.append(hashlib.sha256(raw).hexdigest())
                if captures:
                    if any('reviews' in c for c in captures):
                        require(len(captures) == 1 and 'replayedPairs' in report
                                and report['inputs'].get('award-report.json') == digests[0],
                                'fleet summary must match the replayed award report')
                    report['fleetSlots'] = check_fleet_slots(fleet_plan, report, captures)
                else:
                    report['fleetSlots'] = dict(scope='UNOBSERVED', qualification=False, complete=False)
                report['fleetSlots']['captureSha256'] = digests
                report['fleetSlots']['planSha256'] = hashlib.sha256(raw_plan).hexdigest()
            return report

        previous = None
        if args.previous_cycle is not None:
            require(args.outcomes, '--previous-cycle requires --outcomes')
            with args.previous_cycle.open('rb') as source:
                raw = source.read(MAX_BYTES+1)
            require(len(raw) <= MAX_BYTES, 'previous cycle exceeds 16 MiB')
            previous = json.loads(raw, object_pairs_hook=distinct)
            require(isinstance(previous, dict), 'invalid previous cycle')
        if args.capture_miners is not None:
            from testnet12_dag_miner import stopped_miners
            if args.capture_cycle is None:
                require(not args.rpc_port, 'specify --capture-cycle when joining RPC observations')
                print(json.dumps(miner_report(), sort_keys=True))
                return
        if args.capture_cycle is not None:
            lease, sequence = digest(args.capture_cycle[0]), decimal(args.capture_cycle[1])
            result = capture_agreement(args.rpc_port or [], lambda rpc: capture_cycle(rpc, lease, sequence, outcomes=args.outcomes, previous=previous,
                                                                                   final_mass=args.final_mass, sources=args.merge_sources,
                                                                                   profile_wide=args.profile_wide))
            if previous is not None:
                result['previousCycleSha256'] = hashlib.sha256(raw).hexdigest()
            if args.capture_miners is not None:
                result['minerObservation'] = miner_report(result)
            print(json.dumps(result, sort_keys=True))
            return
        if args.capture_path is not None:
            print(json.dumps(capture_local_paths(args.capture_path, args.rpc_port or [], sources=args.merge_sources), sort_keys=True))
            return
        with args.file.open('rb') as source:
            raw = source.read(MAX_BYTES+1)
        require(len(raw) <= MAX_BYTES, 'export exceeds 16 MiB')
        data = json.loads(raw, object_pairs_hook=distinct)
        report = measure(data)
        report['peerCrossChecks'] = check_local_peers(data, args.rpc_port, sources=args.merge_sources) if args.rpc_port else None
        report['inputSha256'] = hashlib.sha256(raw).hexdigest()
    except (OSError, ValueError, KeyError, TypeError, RuntimeError, IndexError) as exc:
        parser.error(str(exc)[:240])
    print(json.dumps(report, sort_keys=True))


if __name__ == '__main__':
    main()
