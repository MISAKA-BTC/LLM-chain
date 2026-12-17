"""RFC-0020 TX-09. Compare four live observation files with a same-clock event log.

This tool checks evidence consistency and thresholds, never authorizes a release.
Use nanoseconds from one host's monotonic clock. Header time and DAA are not timers.
"""
import argparse
import json
from pathlib import Path

from protected_claim_observation import consensus_params_id, hash64, require, unsigned
from rfc12_acceptance_judgement import Pending, Violation, exactly_one_new_utxo
from testnet12_tx_observations import ROLES, STAGES

SECOND = 1_000_000_000
GAP = 10 * SECOND
LIMITS = dict(generation=GAP, buy=GAP, sell=GAP, withdrawal=600 * SECOND)


def index(rows, key):
    result = {}
    for row in rows:
        identity = hash64(row[key])
        require(identity not in result, f'duplicate {key}')
        result[identity] = row
    return result


def attach_logs(run, paths):
    """Read complete per-session producer logs and CLI stderr, before timing any fills."""
    generated, submitted, payouts = {}, {}, {}
    for path in paths:
        with path.open(encoding='utf-8') as lines:
            for line in lines:
                require('TX09_CLOCK_UNAVAILABLE' not in line, 'missing host clock')
                if 'TX09_GENERATED ' in line:
                    row = json.loads(line.split('TX09_GENERATED ', 1)[1])
                    when = unsigned(row['ns'])
                    if not run['startNs'] <= when <= run['endNs']:
                        continue
                    if row['kind'] in ('receipt', 'slice'):
                        continue
                    block = hash64(row['block'])
                    require(block not in generated, 'duplicate producer event')
                    generated[block] = row
                elif 'TX09_PAYOUT ' in line:
                    row = json.loads(line.split('TX09_PAYOUT ', 1)[1])
                    request, phase = hash64(row['request']), row['phase']
                    events = payouts.setdefault(request, {})
                    require(phase in ('request', 'lock', 'payout') and phase not in events,
                            'unexpected or duplicate payout event')
                    require(hash64(row['genesis']) == run['genesis'], 'payout genesis mismatch')
                    events[phase] = row
                elif 'TX09_ORDER ' in line:
                    row = json.loads(line.split('TX09_ORDER ', 1)[1])
                    tx, ns = hash64(row['tx']), unsigned(row['submittedNs'])
                    submitted[tx] = min(ns, submitted.get(tx, ns))
    require('generated' not in run, 'use only raw producer logs for generation times')
    require(set(submitted) == set(index(run['orders'], 'tx')), 'order log coverage')
    orders = []
    for row in run['orders']:
        ns = submitted[row['tx']]
        require('submittedNs' not in row or row['submittedNs'] == ns, 'later retry or wrong order time')
        orders.append(dict(row, submittedNs=ns))
    requests = index(run['withdrawals'], 'request')
    payments = index(run['payments'], 'request')
    require(requests.keys() == payouts.keys() == payments.keys(), 'payout log coverage')
    timed, dispatched = [], []
    for key, request in requests.items():
        events = payouts[key]
        require(set(events) == {'request', 'lock', 'payout'}, 'incomplete payout trace')
        payment = payments[key]
        for event in events.values():
            require(hash64(event['source']) == request['source']
                    and event['sompi'] == str(unsigned(request['sompi'])), 'payout identity mismatch')
        start, lock, pay = (unsigned(events[k]['ns']) for k in ('request', 'lock', 'payout'))
        lock_tx = hash64(events['lock']['tx'])
        require(events['request']['tx'] is None and lock_tx != payment['payment']
                and hash64(events['payout']['tx']) == payment['payment']
                and start <= lock <= pay and request.get('submittedNs', start) == start
                and request.get('lockTx', lock_tx) == lock_tx and payment.get('paidNs', pay) == pay,
                'payout attempt time or transaction mismatch')
        timed.append(dict(request, submittedNs=start, lockTx=lock_tx, lockDispatchNs=lock))
        dispatched.append(dict(payment, paidNs=pay))
    return dict(run, generated=list(generated.values()), orders=orders, withdrawals=timed, payments=dispatched)


def budget_delta(before, after):
    changes = {}
    require(before.keys() <= after.keys(), 'lost Final inventory')
    for claim, row in after.items():
        hash64(claim)
        final = hash64(row['finalId'])
        require(hash64(row['budget']).endswith('ffff') and type(row['provisional']) is bool
                and unsigned(row['issued'], 16) in (100, 200, 300, 600)
                and sum(unsigned(row[k], 16) for k in STAGES) == row['issued'], 'bad Final inventory')
        prev = before.get(claim)
        if prev is None:
            require(row['consumed'] == 0, 'unobserved permit consumption')
            continue
        require(all(prev[k] == row[k] for k in ('finalId', 'budget', 'issued', 'issuedDaa', 'expiryDaa', 'provisional')),
                'replaced Final budget')
        count = row['consumed'] - prev['consumed']
        require(0 <= count <= prev['reserved'], 'consumed unreserved or reused permit')
        if count:
            changes[claim] = (final, count)
    for key in ('finalId', 'budget'):
        require(len({row[key] for row in after.values()}) == len(after), 'aliased Final inventory')
    return changes


def inventory_at(run, sample):
    inventory = sample['inventory']
    require(not sample['missing'] and inventory['point'] == sample['tip'] and inventory['profile'] == run['profile'],
            'missing or inconsistent permit inventory')
    claims = [hash64(c) for c in inventory['claims']]
    budgets = sample['budgets']
    require(len(set(claims)) == len(claims) <= 256 and set(claims) <= budgets.keys(), 'live Final omitted')
    budget_delta(budgets, budgets)
    for key, budget in budgets.items():
        if budget['unreserved'] or budget['reserved'] or key in claims:
            require(key in claims and unsigned(budget['issuedDaa']) <= sample['daa'] <= unsigned(budget['expiryDaa']),
                    'active rights outside live inventory or deadline')
    return sum(budgets[c]['unreserved'] + budgets[c]['reserved'] for c in claims)


def selected_trace(run, report):
    trace = report['latency']
    require(trace['run'] == run['run'], 'different run')
    history = trace['history']
    chain = list(index(history, 'block'))
    require(2 <= len(chain) <= 4097 and chain[0] == report['start'] and chain[-1] == report['tip'],
            'incomplete history')
    first, last = chain.index(run['anchor']), chain.index(run['through'])
    require(first < last, 'empty normal window')
    path = chain[first:last + 1]
    heights = {r['block']: unsigned(r['daa']) for r in history[first:last + 1]}
    window = set(path)
    accepted = index(trace['accepted'], 'acceptingBlockHash')
    txs, states, earliest = {}, {}, {}
    node = report['samples'][0]['node']
    epoch = report['samples'][0]['epoch']
    require(isinstance(node, str) and node, 'missing node')
    prior_time, seen = 0, []
    for row in report['samples']:
        require((row['node'], row['epoch'], row['genesis'], row['params']) ==
                (node, epoch, run['genesis'], run['params']), 'mixed session')
        now = unsigned(row['observedMonotonicNs'])
        require(prior_time < unsigned(row['readStartedNs']) <= now, 'non-monotonic reads')
        prior_time = now
        tip = row['tip']
        if run['startNs'] <= now <= run['endNs']:
            require(tip in window, 'reorg or missing normal branch')
        if tip not in window:
            continue
        require(not row['missing'] and row['settlement']['profile'] == run['profile']
                and row['settlement']['status'] in ('provisional', 'settled'), 'unavailable market or safety stop')
        require(unsigned(row['daa']) == heights[tip], 'DAA drift')
        inventory_at(run, row)
        state = (row['daa'], row['budgets'], row['position'], row['inventory'])
        if tip in states:
            require(states[tip] == state and seen[-1] == tip, 'unstable selected state')
        else:
            states[tip], earliest[tip] = state, now
            seen.append(tip)
    require(seen == path and earliest[path[0]] <= run['startNs'] and prior_time >= run['evidenceEndNs'],
            'missed selected transition or uncovered measurement boundary')
    heads, expected, previous = {}, {}, path[0]
    budget_delta(states[previous][1], states[previous][1])
    for block in history[first + 1:last + 1]:
        tip = block['block']
        daa, budgets, _, _ = states[tip]
        require(daa == unsigned(block['daa']) and daa >= states[previous][0], 'wrong selected DAA')
        require(ROLES.get(unsigned(block['algo'], 8)) == block['role'] and block['role'] not in ('heartbeat', 'base', 'unknown') and ((block['algo'] in (6, 9) and block.get('blockKind') == 'REAL')
                or (block['algo'] == 7 and block.get('blockKind') == '')),
                'recovery or unidentified block in normal window')
        changes = budget_delta(states[previous][1], budgets)
        for claim, (final, count) in changes.items():
            entry = budgets[claim]
            require(unsigned(entry['issuedDaa']) <= daa <= unsigned(entry['expiryDaa']), 'permit outside original term')
            expected[tip, claim, final] = count
        for head in trace['heads'][tip]:
            carrier = hash64(head['block'])
            require(head['kind'] in ('slice', 'execTx') and carrier not in heads, 'ambiguous or duplicate carrier')
            heads[carrier] = (tip, head['kind'], head['round'], head['permitIndex'])
        for tx in accepted[tip]['acceptedTransactionIds']:
            require(hash64(tx) not in txs, 'duplicate selected transaction')
            txs[tx] = (previous, tip)
        previous = tip
    orders = {tx: (raw, hash64(trace['orderSources'][tx])) for tx, raw in trace['orders'].items() if tx in txs}
    return node, (history[first:last + 1], states, heads, expected, txs, orders, trace['schedule']), earliest


def normal_blocks(run, evidence, first_seen):
    history, states, heads, expected, _, _, schedule = evidence
    # Require every eligible generated block, including anchored carriers,
    # and never credit SLICE or a recovery block as a TX.
    palw = {r['block'] for r in history[1:] if r['algo'] in (6, 9)}
    carriers = {h for h, (_, kind, _, _) in heads.items() if kind == 'execTx'}
    algos = {b['block']: b['algo'] for b in history}
    parents = {b['block']: a['block'] for a, b in zip(history, history[1:])}
    spent, slots = set(), set()
    require(carriers and not palw & carriers, 'no distinct EXEC_TX carriers')
    generated = index(run['generated'], 'block')
    require(set(generated) == palw | carriers and len(generated) >= 2, 'missing or extra generation times')
    used, times = {}, []
    for block, row in generated.items():
        when = unsigned(row['ns'])
        if block in carriers:
            cover, _, rnd, permit = heads[block]
            require(row['algo'] == 10 and row['kind'] == 'execTx' and unsigned(row['round']) == rnd
                    and unsigned(row['permitIndex'], 16) == permit < 10, 'wrong PXE2 permit coordinates')
            slot = unsigned(row['slot'])
            require(slot not in slots and permit == 0, 'duplicate slot or invalid scheduled index')
            slots.add(slot)
            work = hash64(row['work'])
            assignment = schedule[str(slot)]
            unsigned(assignment['generation'])
            unsigned(assignment['round'])  # SCHEDULE round, distinct from the signed PXE2 round.
            state = assignment['state']
            for field in ('scheduleId', 'freezeBlock', 'creditSet', 'reservation', 'allocationPolicy'):
                hash64(state[field])
            require(state['eligible'] is True and unsigned(state['firstSlot']) <= slot < unsigned(state['endSlotExclusive'])
                    and state['assignment'] == [work, 'Transactions'], 'no matching retained EXEC_TX assignment')
            require(work not in spent, 'repeated child permit')
            spent.add(work)
            sources = [(claim, budget) for claim, budget in states[parents[cover]][1].items()
                       if budget['budget'] == work[:124] + 'ffff']
            require(len(sources) == 1 and int(work[-4:], 16) < sources[0][1]['issued'], 'unknown child permit')
            claim, budget = sources[0]
            require(parents[cover] not in generated or unsigned(generated[parents[cover]]['ns']) <= when,
                    'carrier predates selected parent')
            require(cover not in generated or when <= unsigned(generated[cover]['ns']),
                    'carrier generated after its covering block')
            key = (cover, claim, budget['finalId'])
            used[key] = used.get(key, 0) + 1
        else:
            require(row['algo'] == algos[block] and row['kind'] == 'palw', 'non-PALW producer')
            cover = block
        require(run['startNs'] <= when <= run['endNs'] and when <= first_seen[cover], 'generation outside observation')
        times.append(when)
    require(used == expected, 'EXEC_TX count differs from selected Final consumption')
    ordered = [generated[r['block']]['ns'] for r in history[1:] if r['block'] in palw]
    require(ordered == sorted(ordered), 'out of order PALW generation')
    times.sort()
    edges = [run['startNs'], *times, run['endNs']]
    return max(b-a for a, b in zip(edges, edges[1:]))


def trade_amounts(before, after, wire, side):
    """Replay an isolated ordinary-owner fill with RFC-0016 integer arithmetic."""
    for state in (before, after):
        supply = sum(unsigned(state[key], 128) for key in ('inventoryAtoms', 'holderAtoms', 'retiredAtoms'))
        require(supply == unsigned(state['issuedAtoms'], 128) and state['inventoryAtoms'] > 0
                and unsigned(state['balanceAtoms'], 128) <= state['holderAtoms'], 'POSITION supply mismatch')
        require(unsigned(state['realSompi'], 128) >= unsigned(state['seedFloorSompi'], 128), 'reserve below floor')
        require(0 < unsigned(state['virtualSompi'], 128) + state['realSompi'] < 2**128, 'invalid effective reserve')
    require(all(before[key] == after[key] for key in
                ('virtualSompi', 'seedFloorSompi', 'issuedAtoms', 'retiredAtoms', 'creator', 'nextNonce')),
            'unrelated market changes in the dedicated fill')
    require(before['tradingAuthorized'] is True and before['payeesAdmitted'] is True
            and before['creator'] in ('genesis', 'registered'), 'missing selected trade authorization')
    inventory, reserve = before['inventoryAtoms'], before['realSompi'] + before['virtualSompi']
    buy = side == 'buy'
    if buy:
        gross = int.from_bytes(wire[146:154], 'little')
    else:
        atoms = int.from_bytes(wire[146:162], 'little')
        require(0 < atoms <= before['balanceAtoms'], 'insufficient POSITION')
        gross = unsigned(reserve * atoms // (inventory + atoms))
    burn = gross * 50 // 1000
    registrant = gross * 10 // 1000 if before['creator'] == 'registered' else 0
    net = gross - burn - registrant
    if buy:
        require(reserve + net < 2**128, 'buy reserve overflow')
        atoms = inventory * net // (reserve + net)
        require(atoms >= int.from_bytes(wire[154:170], 'little'), 'buy minimum')
    else:
        require(net >= int.from_bytes(wire[162:170], 'little'), 'sell minimum net proceeds')
    delta = atoms if buy else -atoms
    require(atoms > 0 and net > 0 and after['inventoryAtoms'] == inventory - delta
            and after['holderAtoms'] == before['holderAtoms'] + delta
            and after['balanceAtoms'] == before['balanceAtoms'] + delta
            and after['realSompi'] == before['realSompi'] + (net if buy else -gross),
            'POSITION, inventory or real reserve does not match the integer quote')
    return dict(atoms=atoms, grossSompi=gross, burnSompi=burn, registrantSompi=registrant, netSompi=net)


def trades(run, evidence, first_seen, last_seen):
    _, states, heads, _, txs, payloads, _ = evidence
    producers = index(run['generated'], 'block')
    require(set(payloads) == set(index(run['orders'], 'tx')), 'missing or unreported order')
    maxima, seen, quotes = {}, set(), {}
    for tx, order in index(run['orders'], 'tx').items():
        side = order['side']
        require(side in ('buy', 'sell') and tx in txs, 'order missing or wrong side')
        parent, tip = txs[tx]
        require(tip not in seen, 'aggregate market change cannot identify two fills')
        seen.add(tip)
        before, after = states[parent][2], states[tip][2]
        # Dedicated ordinary-owner probe. A bond balance is a different position.
        raw, carrier = payloads[tx]
        require(heads[carrier][:2] == (tip, 'execTx'), 'order not in an accepted EXEC_TX')
        wire = bytes.fromhex(raw)
        require(len(wire) == (174 if side == 'buy' else 170) and wire[:8] == b'MOE3AM01'
                and wire[8:72].hex() == run['genesis'] and wire[72:136].hex() == order['model']
                and wire[136] == 0 and wire[145] == (0 if side == 'buy' else 1)
                and 0 <= int.from_bytes(wire[137:145], 'little') - states[tip][0] <= 4000, 'wrong MOE3 body or expired order')
        for state in (before, after):
            require((state['model'], state['owner']) == (hash64(order['model']), hash64(order['owner'])),
                    'different position')
        quote = trade_amounts(before, after, wire, side)
        quotes[tx] = quote
        require(hash64(before['root']) != hash64(after['root'])
                and quote['atoms'] == unsigned(order['filledAtoms'], 128)
                and quote['netSompi' if side == 'buy' else 'grossSompi'] == unsigned(order['reserveDelta']),
                'reported fill differs from the selected integer quote')
        submitted = unsigned(order['submittedNs'])
        require(run['startNs'] <= submitted <= unsigned(producers[carrier]['ns']) <= first_seen[tip]
                <= last_seen[tip] <= run['endNs'], 'order outside timed window')
        maxima[side] = max(maxima.get(side, 0), last_seen[tip] - submitted)
    require(set(maxima) == {'buy', 'sell'}, 'both POSITION directions required')
    return maxima, quotes


def payout_history(trace):
    """Mirror the collector's ordered, unique acceptance rows including empty blocks."""
    path = list(index(trace['history'], 'block'))
    selected = index(trace['accepted'], 'acceptingBlockHash')
    require(list(selected) == path[1:], 'incomplete selected payout history')
    accepted = {}
    for block, entry in selected.items():
        ids = entry['acceptedTransactionIds']
        require(isinstance(ids, list), 'missing accepted IDs')
        for tx in ids:
            require(hash64(tx) not in accepted, 'repeated selected acceptance')
            accepted[tx] = block
    return {block: i for i, block in enumerate(path)}, accepted


def withdrawals(run, reports):
    nodes = {report['samples'][0]['node']: report['samples'] for report in reports}
    requests = index(run['withdrawals'], 'request')
    require(requests, 'no eligible LMC withdrawal')
    payments = index(run['payments'], 'payment')
    by_request = index(payments.values(), 'request')
    require(requests.keys() == by_request.keys(), 'unmatched or missing external payment')
    sources, phases = set(), {}
    destinations = {r['destination'] for r in requests.values()}
    require(len(destinations) == len(requests), 'withdrawal destinations must be dedicated')
    outputs = reports[0]['latency']['destinationOutputs']
    require(set(outputs) == destinations and all(r['latency']['destinationOutputs'] == outputs for r in reports),
            'unreported or inconsistent destination outputs')
    paths = {r['samples'][0]['node']: payout_history(r['latency']) for r in reports}
    for key, request in requests.items():
        source = hash64(request['source'])
        require(source not in sources, 'second use of withdrawal source')
        sources.add(source)
        payment = by_request[key]
        require(payment['kind'] == 'lmcPaid' and payment['source'] == source
                and isinstance(request['destination'], str) and request['destination']
                and payment['destination'] == request['destination']
                and unsigned(payment['sompi']) == unsigned(request['sompi']) > 0,
                'receipt alone, wrong asset, source, amount or destination')
        rows = outputs[request['destination']]
        require(len(rows) == 1 and rows[0]['tx'] == hash64(payment['payment'])
                and unsigned(rows[0]['index'], 32) == unsigned(payment['index'], 32)
                and unsigned(rows[0]['sompi']) == payment['sompi'], 'unexpected or repeated payout in selected history')
        # A common root alone does not put the lock under that prefix.
        # Require both acceptances on the same retained branch on every reader.
        lock, prefix = hash64(request['lockTx']), hash64(payment['prefix'])
        payout_block = hash64(rows[0]['block'])
        lock_blocks = set()
        for heights, accepted in paths.values():
            locked = accepted.get(lock)
            lock_blocks.add(locked)
            require(locked is not None and accepted.get(payment['payment']) == payout_block
                    and prefix in heights and heights[locked] <= heights[prefix] < heights[payout_block],
                    'lock not protected on selected branch before payment')
        require(len(lock_blocks) == 1, 'different selected lock blocks')
        start, paid = unsigned(request['submittedNs']), unsigned(payment['paidNs'])
        require(run['startNs'] <= start <= run['endNs'] and start <= paid <= run['evidenceEndNs'], 'invalid LMC timestamps')
        require(set(request['protection']) == set(nodes), 'missing withdrawal observer')
        completed, roots, protected_at = [], set(), []
        for node, proof in request['protection'].items():
            require(hash64(proof['prefix']) == hash64(payment['prefix'])
                    and unsigned(proof['sourceProtectedNs']) <= start
                    and start <= unsigned(request.get('lockDispatchNs', start)) <= unsigned(proof['requestProtectedNs']) <= paid
                    and proof['openHolds'] == [] and proof['safetyFault'] is False,
                    'unprotected or held LMC payout')
            protected_at.append(proof['requestProtectedNs'])
            heights, _ = paths[node]
            address = request['destination']
            seen = None
            protected = {hash64(sample['settlement']['settled']['root']) for sample in nodes[node]
                         if proof['requestProtectedNs'] <= sample['observedMonotonicNs'] <= paid
                         and (sample['settlement'].get('settled') or {}).get('block') == proof['prefix']
                         and sample['settlement']['profile'] == run['profile']
                         and sample['settlement']['status'] in ('provisional', 'settled')}
            roots.update(protected)
            require(protected and len(roots) == 1, 'no common protected root before payment')
            for sample in nodes[node]:
                when = sample['observedMonotonicNs']
                require(sample['settlement']['status'] != 'safetyStop'
                        and sample['settlement']['profile'] == run['profile'], 'safety stop or profile change during payout')
                if proof['requestProtectedNs'] <= when <= paid:
                    require(heights[prefix] <= heights.get(sample['tip'], -1) < heights[payout_block],
                            'protected observation outside selected pre-payment history')
                    require(sample['settlement']['status'] in ('provisional', 'settled')
                            and (sample['settlement'].get('settled') or {}).get('block') == proof['prefix'],
                            'protection lost before payment')
                entries = sample['destinations'][address]
                if not entries:
                    require(seen is None, 'payout disappeared')
                    continue
                require(when >= paid and len(entries) == 1 and entries[0]['address'] == address
                        and entries[0]['utxoEntry']['isCoinbase'] is False, 'early, duplicate or foreign payment')
                output = exactly_one_new_utxo([], entries, request['sompi'], request['sompi'])
                require(output['outpoint'] == f"{hash64(payment['payment'])}:{unsigned(payment['index'], 32)}", 'wrong LMC output')
                if seen is None:
                    seen = when
            require(seen is not None and seen <= run['evidenceEndNs'], 'LMC output missing from selected state')
            require(heights[next(s['tip'] for s in nodes[node] if s['observedMonotonicNs'] == seen)] >= heights[rows[0]['block']],
                    'output visible before its selected acceptance')
            completed.append(seen)
        ready = max(protected_at)
        phases[key] = dict(requestToProtectedNs=ready-start, protectedToPaymentNs=paid-ready,
                           paymentToLastReadNs=max(completed)-paid, totalNs=max(completed)-start)
    return phases


def check_reorg(run, reports):
    reorg = run['faults']['reorg']
    require(hash64(reorg['oldTip']) != hash64(reorg['newTip']) and reorg['orphanPayments'] == []
            and reorg['replayedRoots'] == reorg['canonicalRoots'], 'reorg inconsistency')
    for key in ('utxo', 'market', 'evm'):
        hash64(reorg['canonicalRoots'][key])
    old, new = reorg['oldTip'], reorg['newTip']
    witnessed = []
    for report in reports:
        trace = report['latency']
        path = [r['block'] for r in trace['history']]
        require(old not in path and new in path and path.index(new) > path.index(run['through']),
                'planned reorg not on the final selected suffix')
        samples = [s for s in report['samples'] if run['endNs'] < s['observedMonotonicNs'] <= run['evidenceEndNs']]
        former = [s['observedMonotonicNs'] for s in samples if s['tip'] == old]
        replacement = [s['observedMonotonicNs'] for s in samples if s['tip'] == new]
        require(replacement, 'replacement tip not observed')
        if former:
            change = trace['branchChanges'][old]
            added = change['added']
            start = path.index(added[0])
            require(max(former) < min(replacement) and old in change['removed'] and not set(change['removed']).intersection(path)
                    and new in added and added == path[start:start+len(added)], 'missing observed fork switch')
            witnessed.append(change)
    require(witnessed and all(v == witnessed[0] for v in witnessed), 'no consistent observed disconnection')


def check_conflict(run, reports):
    conflict = run['faults']['doubleSpend']
    require(len(set(map(hash64, conflict['attempts']))) >= 2 and len(conflict['accepted']) <= 1
            and set(conflict['accepted']) <= set(conflict['attempts'])
            and len(conflict['payments']) <= len(conflict['accepted']), 'conflicting spends')
    fault = conflict
    source = dict(transactionId=hash64(fault['sourceTx']), index=unsigned(fault['sourceIndex'], 32))
    expected = reports[0]['latency']['conflictSpends']
    require(len(expected) <= 1 and [row['tx'] for row in expected] == fault['accepted'],
            'dedicated input spend differs from audit')
    for report in reports:
        trace = report['latency']
        require(trace['conflictInput'] == source and trace['conflictSpends'] == expected,
                'conflict input or selected spends differ')
        selected = index(trace['accepted'], 'acceptingBlockHash')
        accepted = [tx for row in selected.values() for tx in row['acceptedTransactionIds'] if tx in fault['attempts']]
        all_ids = {tx for row in selected.values() for tx in row['acceptedTransactionIds']}
        require(all(hash64(payment) in all_ids for payment in fault['payments']), 'unobserved conflict payout')
        require(accepted == fault['accepted'] and all(row['tx'] in selected[hash64(row['block'])]['acceptedTransactionIds']
                                                    for row in expected), 'conflict spend not selected exactly once')


def recovery(run, reports):
    """Measure a planned exhaustion, fresh supply and first selected consumption."""
    exhausted = run['faults']['exhausted']
    require(unsigned(exhausted['available']) == 0 and unsigned(exhausted['consumed']) == 0
            and unsigned(exhausted['recoveryCredits']) == 0 and exhausted['marketSubstitution'] is False
            and run['endNs'] <= unsigned(exhausted['startNs']) < unsigned(exhausted['resumeNs']) <= run['evidenceEndNs'], 'invalid exhaustion recovery')
    fault = exhausted
    empty, opened, resumed = (hash64(fault[field]) for field in ('emptyTip', 'reservedTip', 'resumedTip'))
    claim = hash64(fault['newClaim'])
    require(len({empty, opened, resumed}) == 3, 'recovery lacks three distinct states')
    views, arrivals, reserved_at = [], [], []
    for report in reports:
        trace = report['latency']
        path = [row['block'] for row in trace['history']]
        i, j, k = map(path.index, (empty, opened, resumed))
        require(path.index(run['through']) < i < j and j + 1 == k, 'recovery outside selected suffix')
        samples = [s for s in report['samples'] if fault['startNs'] <= s['observedMonotonicNs'] <= run['evidenceEndNs']]
        def first(tip):
            return next((s for s in samples if s['tip'] == tip), None)
        a, b, c = map(first, (empty, opened, resumed))
        require(a and b and c and a['observedMonotonicNs'] < b['observedMonotonicNs'] < c['observedMonotonicNs'],
                'missing or unordered recovery samples')
        require(inventory_at(run, a) == 0 and claim not in a['budgets'] and inventory_at(run, b) > 0,
                'rights not exhausted or new Final missing')
        inventory_at(run, c)
        budget = b['budgets'][claim]
        require(a['daa'] <= budget['issuedDaa'] <= b['daa'] <= c['daa'] <= budget['expiryDaa']
                and budget['reserved'] > 0 and budget['consumed'] == 0
                and budget_delta(b['budgets'], c['budgets']) == {claim: (budget['finalId'], 1)},
                'recovery lacks newly reserved and consumed rights')
        require(all(old['finalId'] != budget['finalId'] and old['budget'] != budget['budget']
                    for sample in report['samples'] if sample['observedMonotonicNs'] <= a['observedMonotonicNs']
                    for old in sample['budgets'].values()),
                'old Final reused at recovery')
        carriers = [hash64(h['block']) for h in trace['heads'][resumed] if h['kind'] == 'execTx']
        require(len(carriers) == 1 and trace['history'][k]['blockKind'] == 'REAL' and trace['history'][k]['algo'] in (6, 9),
                'missing first EXEC_TX covered by real PALW')
        views.append(([(s['tip'], s['daa'], s['inventory'], s['budgets']) for s in (a, b, c)], carriers))
        reserved_at.append(b['observedMonotonicNs'])
        arrivals.append(c['observedMonotonicNs'])
    require(all(v == views[0] for v in views) and max(arrivals) == fault['resumeNs'], 'four-node recovery mismatch')
    return dict(totalNs=max(arrivals) - fault['startNs'],
                exhaustionToReservationNs=max(reserved_at) - fault['startNs'],
                reservationToFirstUseNs=max(arrivals) - max(reserved_at))


def safety(run, evidence):
    # No permission to trade away deadlines or safety for performance.
    counters = ('unexplainedOutflowSompi', 'doublePayments', 'prematurePayouts', 'deadlineViolations',
                'recoveryMarketBlocks', 'unauthorizedPermits')
    violations = [key for key in counters if unsigned(run['audit'][key]) != 0]
    require(not violations, ', '.join(violations))
    models = index(run['models'], 'model')
    require(len(models) >= 2 and all(hash64(order['model']) in models for order in run['orders']),
            'missing concurrent or traded model')
    duties = index(run['duties'], 'duty')
    require({'court', 'gc2'} <= {r['kind'] for r in duties.values()}, 'missing contested duties')
    for row in duties.values():
        require(row['kind'] != 'model', 'duty cannot count as another model')
        require(unsigned(row['completedDaa']) <= unsigned(row['originalDeadlineDaa']), 'missed original duty deadline')
    # Half-open intervals: an end at another task's start is not overlap.
    edges = []
    for kind, row in [('model', m) for m in models.values()] + [(r['kind'], r) for r in duties.values()]:
        start, end = unsigned(row['startNs']), unsigned(row['endNs'])
        require(start < end, 'empty duty or model interval')
        start, end = max(start, run['startNs']), min(end, run['endNs'])
        if start < end and kind in ('model', 'court', 'gc2'):
            edges.extend(((start, 1, kind), (end, -1, kind)))
    # An overlap during a silent period does not exercise a trade under load.
    order_blocks = {carrier for _, carrier in evidence[5].values()}
    for row in run['generated']:
        if row['kind'] == 'execTx' and row['block'] in order_blocks:
            edges.append((unsigned(row['ns']), 2, 'fill'))
    active = dict(model=0, court=0, gc2=0)
    for _, change, kind in sorted(edges):
        if kind == 'fill':
            if active['model'] >= 2 and active['court'] and active['gc2']:
                break
        else:
            active[kind] += change
    else:
        raise ValueError('no measured EXEC_TX fill during concurrent model, Court and GC2 work')


def evaluate(run, reports):
    for field in ('run', 'genesis', 'profile', 'anchor', 'through'):
        hash64(run[field])
    consensus_params_id(run['params'])
    require(run['clock'] == 'same-host-monotonic-ns' and run['accelerated'] is False
            and run['manual'] is False and run['forcedTicket'] is False and run['dummyBlocks'] is False,
            'ineligible clock or intervention')
    require(unsigned(run['startNs']) < unsigned(run['endNs']) <= unsigned(run['evidenceEndNs']), 'invalid window')
    require(len(reports) == 4, 'four node traces required')
    traces = [selected_trace(run, report) for report in reports]
    nodes = {node for node, _, _ in traces}
    evidence = traces[0][1]
    require(len(nodes) == 4 and all(t[1] == evidence for t in traces), 'four distinct nodes must agree')
    times = [row[2] for row in traces]
    first = {tip: min(t[tip] for t in times) for tip in times[0]}
    last = {tip: max(t[tip] for t in times) for tip in times[0]}
    measured, errors, withdrawal_phases, quotes = {}, {}, {}, {}
    for key, check in [('generation', lambda: normal_blocks(run, evidence, first)),
                       ('position', lambda: trades(run, evidence, first, last)),
                       ('withdrawal', lambda: withdrawals(run, reports))]:
        try:
            result = check()
            if key == 'position':
                maxima, quotes = result
                measured.update(maxima)
            elif key == 'withdrawal':
                withdrawal_phases = result
                measured[key] = max(r['totalNs'] for r in result.values())
            else:
                measured[key] = result
        except (KeyError, ValueError, TypeError, IndexError, AttributeError, Pending, Violation) as error:
            errors[key] = str(error)
    exceeded = [key for key, limit in LIMITS.items() if key in measured and measured[key] > limit]
    # Reuse one four-node observation for independent fault checks. A blocked
    # check must never suppress other diagnostics or permit a release.
    recovery_phases, fault_errors = {}, {}
    for name, check in [('auditAndLoad', lambda: safety(run, evidence)),
                        ('reorg', lambda: check_reorg(run, reports)),
                        ('doubleSpend', lambda: check_conflict(run, reports)),
                        ('exhausted', lambda: recovery(run, reports))]:
        try:
            result = check()
            if name == 'exhausted':
                recovery_phases = result
        except (KeyError, ValueError, TypeError, IndexError, AttributeError, Pending, Violation) as error:
            fault_errors[name] = str(error)
    if fault_errors:
        errors['safety'] = ', '.join(f'{name}={reason}' for name, reason in fault_errors.items())
    phases = {}
    if 'generation' not in errors and 'position' not in errors:
        produced = {r['block']: r['ns'] for r in run['generated']}
        for order in run['orders']:
            tx = order['tx']
            carrier = evidence[5][tx][1]
            covered = evidence[4][tx][1]
            phases[tx] = dict(carrier=carrier, acceptedIn=covered,
                              submissionToGenerationNs=produced[carrier] - order['submittedNs'],
                              generationToFirstReadNs=first[covered] - produced[carrier],
                              firstToLastReadNs=last[covered] - first[covered])
    # The release goal includes a 600 s target. RFC-0020 TX-09 leaves the
    # protection wait uncapped. A late protected payment is still a missed
    # target. A missing observation supplies neither a time nor protection.
    withdrawal_target = ('UNOBSERVED' if 'withdrawal' not in measured else
                         'EXCEEDED' if 'withdrawal' in exceeded else 'WITHIN_TARGET')
    tx09_blocked = bool(errors or any(k != 'withdrawal' for k in exceeded))
    return dict(status='BLOCKED' if errors or exceeded else 'WITHIN_LIMITS_PENDING_REVIEW', orderPhases=phases, tradeQuotes=quotes,
                withdrawalTargetStatus=withdrawal_target,
                tx09EvidenceStatus='BLOCKED' if tx09_blocked else 'PENDING_INDEPENDENT_REVIEW',
                recoveryNs=recovery_phases.get('totalNs'), recoveryPhases=recovery_phases, faultErrors=fault_errors,
                withdrawalPhases=withdrawal_phases, elapsedNs=measured, limitsNs=LIMITS.copy(),
                exceeded=exceeded, errors=errors, qualifyingRuns=0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('events', type=Path)
    parser.add_argument('reports', nargs=4, type=Path)
    parser.add_argument('--event-log', action='append', type=Path, required=True,
                        help='complete dedicated producer log or CLI stderr, repeat for each file')
    args = parser.parse_args()
    try:
        result = evaluate(attach_logs(json.loads(args.events.read_bytes()), args.event_log), [json.loads(f.read_bytes()) for f in args.reports])
    except (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError) as error:
        result = dict(status='BLOCKED', errors={'trace': str(error)}, qualifyingRuns=0,
                      withdrawalTargetStatus='UNOBSERVED', tx09EvidenceStatus='BLOCKED')
    print(json.dumps(result, allow_nan=False))
    return int(result['status'] == 'BLOCKED')


if __name__ == '__main__':
    raise SystemExit(main())
