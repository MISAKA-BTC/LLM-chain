"""Read-only RFC-0020 TX-04/05/08/09 observations. Never issues a qualification.

Example: python3 scripts/drills/testnet12_tx_observations.py --rpc 127.0.0.1:26314
    --start BLOCK --claim CLAIM --position MODEL OWNER --samples 10 --interval 1

--series-receipts accepts the selected CLI series_award_receipts.rs JSON. Use a
retained start block earlier than the first Final. Header times are chain clocks.
A permit is counted only from the native budget, never from an algorithm ID.
"""
import argparse
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import time

from misaka_wrpc_json import WsRpc
from protected_claim_observation import block_read, consensus_params_id, hash64, require, unsigned
from rfc12_acceptance_observe import context, utxo_entries
from testnet12_exec_carriers import block_carriers, network_domain

# Historical TX-09 algorithm labels. The "base" label for generic PoW
# does not identify the PALW BASE class. Derive observed roles separately.
ROLES = {1: 'base', 2: 'base', 3: 'base', 4: 'llm', 5: 'ollama', 6: 'palw',
         7: 'receipt', 8: 'heartbeat', 9: 'exec', 10: 'round'}
STAGES = ('consumed', 'reserved', 'invalidated', 'expired', 'unreserved')
METRICS = dict(processMetrics=True, connectionMetrics=False, bandwidthMetrics=False,
               consensusMetrics=False, storageMetrics=True, customMetrics=False)


def observed_role(row):
    """Match palw_block_kind_v1. An observed REAL header alone proves no award."""
    algo, kind = row.get('algo'), row.get('blockKind')
    if type(algo) is not int:
        return 'unknown'
    if algo in (6, 9):
        if kind in ('FALLBACK', 'LEGACY_FLOOR'):
            return 'base'
        return ROLES[algo] if kind == 'REAL' else 'unknown'
    if algo == 8:
        return 'heartbeat' if kind in (None, '', 'LEGACY_HEARTBEAT') else 'unknown'
    if algo == 10:
        return 'round' if kind in (None, '', 'EXEC') else 'unknown'
    if kind not in (None, ''):
        return 'unknown'
    return 'legacyPow' if algo in (1, 2, 3) else ROLES.get(algo, 'unknown')


def history(rpc, tip, start, maximum, *, capture=False, retain_edges=False):
    """Walk the execution branch, inclusive of the start as a timing baseline."""
    seen, rows = set(), []
    while True:
        require(tip not in seen and len(rows) <= maximum, 'cycle or start outside bounded history')
        seen.add(tip)
        block = block_read(rpc, tip)
        header = block['header']
        algo = unsigned(header['powAlgoId'], 8)
        kind = block['verboseData'].get('blockKind')
        if capture:
            require(isinstance(kind, str), 'missing RPC block kind')
        row = dict(block=tip, timestampMs=unsigned(header['timestamp']), daa=unsigned(header['daaScore']),
                   algo=algo, blockKind=kind)
        row['role'] = observed_role(row)
        rows.append(row)
        if tip == start:
            return rows[::-1]
        if unsigned(header['version'], 16) == 3:
            tip = hash64(header['gc2Extension']['securityParent'])
        else:
            require('gc2Extension' not in header, 'unexpected versioned parent')
            tip = hash64(block['verboseData']['selectedParentHash'])
        if retain_edges:
            row['parent'] = tip


def block_stats(rows):
    """Intervals are elapsed header time, including the baseline's first gap."""
    # Do not trust pre-existing algorithm-only labels in archived rows.
    classified = [observed_role(row) for row in rows]
    roles = Counter(classified[1:])
    count = len(rows) - 1
    times = [r['timestampMs'] for r in rows]
    gaps = [b-a for a, b in zip(times, times[1:])]
    ordered = all(g >= 0 for g in gaps)
    elapsed = times[-1] - times[0]
    heartbeat = [row['timestampMs'] for row, role in zip(rows, classified) if role == 'heartbeat']
    recovery_start, recoveries, unknown = None, [], []
    for row, role in zip(rows[1:], classified[1:]):
        if role == 'unknown':
            unknown.append(row['block'])
            # The first subsequent REAL header cannot time a gap through missing evidence.
            recovery_start = None
        elif role in ('base', 'heartbeat') and recovery_start is None:
            recovery_start = row
        elif role in ('palw', 'exec') and recovery_start is not None:
            recoveries.append(dict(firstRecoveryBlock=recovery_start['block'], nextPalwOrExec=row['block'],
                                   headerGapMs=row['timestampMs']-recovery_start['timestampMs'] if ordered else None))
            recovery_start = None
    return dict(blocks=count, roleCounts=dict(roles), roleShares={k: n/count for k, n in roles.items()},
                headerBps=count*1000/elapsed if elapsed > 0 and ordered else None,
                maximumHeaderGapMs=max(gaps, default=None) if ordered else None,
                maximumHeartbeatHeaderGapMs=max((b-a for a, b in zip(heartbeat, heartbeat[1:])), default=None) if ordered else None,
                recoverySequences=recoveries, openRecoveryStart=recovery_start and recovery_start['block'],
                unknownRoleBlocks=unknown, recoveryScope='HEADER_KINDS_ONLY',
                headerClockNondecreasing=ordered)


def budget(rpc, tip, daa, claim):
    reply = rpc.call('getPalwFenceSchedule', dict(view='exec-tx-budget', key=f'{tip}/{claim}'))
    require(reply['available'] is True and unsigned(reply['nowDaa']) == daa, 'budget tip DAA mismatch')
    data = json.loads(reply['viewJson'])
    require(data['point'] == tip and data['claim'] == claim, 'budget refers to another tip or claim')
    row = data['budget']
    require(reply['found'] is (row is not None), 'budget presence differs')
    if row is None:
        return None
    require(hash64(row['budget']).endswith('ffff') and hash64(row['finalId'])
            and type(row['provisional']) is bool, 'invalid budget identity')
    require(unsigned(row['issuedDaa']) <= daa and row['issuedDaa'] < unsigned(row['expiryDaa']),
            'invalid issuance window')
    require(unsigned(row['issued'], 16) in (100, 200, 300, 600)
            and sum(unsigned(row[k], 16) for k in STAGES) == row['issued'], 'nonconserving permit inventory')
    return row


def read_generation(rpc):
    dag = rpc.call('getBlockDagInfo')
    node = rpc.call('getPalwNodeStatus')
    require(node['pruningImportStable'] is True, 'unstable import')
    return context(dag, node), hash64(dag['sink']), hash64(node['genesisHash']), consensus_params_id(node['consensusParamsId'])


class GenerationMoved(ValueError):
    pass


def sample(rpc, claims, position, *, capture=False, destinations=()):
    started = time.monotonic_ns()
    stamp, tip, genesis, params = read_generation(rpc)
    peer = rpc.call('getInfo')['p2pId']
    require(isinstance(peer, str) and peer, 'missing node identity')
    daa = unsigned(block_read(rpc, tip)['header']['daaScore'])
    missing, budgets, inventory = {}, {}, None
    if capture:
        try:
            result = rpc.call('getPalwFenceSchedule', dict(view='exec-tx-live-claims', key=tip))
            require(result['available'] is True and result['found'] is True and unsigned(result['nowDaa']) == daa,
                    'incomplete live budget discovery')
            inventory = json.loads(result['viewJson'])
            require(inventory['point'] == tip and hash64(inventory['profile']), 'inventory on another branch')
            live = [hash64(c) for c in inventory['claims']]
            require(len(set(live)) == len(live) <= 256, 'duplicate or excessive live inventory')
            claims = sorted(set(claims).union(live))
            require(len(claims) <= 256, 'budget capture exceeds session bound')
        except RuntimeError as exc:
            missing['inventory'] = str(exc)
    for claim in claims:
        try:
            row = budget(rpc, tip, daa, claim)
            if row is None:
                # TX-09 may name a claim ahead of its Final. A confirmed
                # absence is a state observation. Read errors still block it.
                if not capture:
                    missing[claim] = 'no budget at selected point'
            else:
                budgets[claim] = row
        except RuntimeError as exc:
            missing[claim] = str(exc)
    for key in ('budget', 'finalId'):
        require(len({r[key] for r in budgets.values()}) == len(budgets), 'duplicate permit source')
    settlement = market = None
    if position:
        model, owner = position
        try:
            p = rpc.call('getMoe3Position', dict(parent=tip, model=model, owner=owner, spender=owner, bondTxid='', bondIndex=0))
            require(p['parent'] == tip and p['model'] == model, 'position context differs')
            if capture:
                require(p['quantityProfile'] == 'MOE3' and p['decimals'] == 8, 'unexpected POSITION units')
                terms = rpc.call('getPalwFenceSchedule', dict(view='moe3-market', key=model))
                require(terms['available'] is True and terms['found'] is True, 'missing MOE3 fee schedule')
                view = json.loads(terms['viewJson'])
                if view['selectedBlock'] != tip:
                    raise GenerationMoved('selected generation moved during market read')
                require(view['model'] == model and view['kind'] == 'palwMoe3Market', 'wrong market terms')
                market = dict(model=model, owner=owner, root=hash64(p['root']), creator=view['creator'],
                              tradingAuthorized=view['tradingAuthorized'], payeesAdmitted=view['tradeFeePayeesAdmitted'],
                              tradeBurnPermille=view.get('tradeBurnPermille'), tradeCreatorPermille=view.get('tradeCreatorPermille'))
                for key in ('balanceAtoms', 'realSompi', 'virtualSompi', 'inventoryAtoms', 'holderAtoms', 'retiredAtoms',
                            'issuedAtoms', 'seedFloorSompi', 'nextNonce'):
                    value = p[key]
                    require(isinstance(value, str) and value.isascii() and value.isdigit()
                            and str(int(value)) == value, 'invalid market integer')
                    market[key] = unsigned(int(value), 128)
            settlement = p.get('settlement')
            if settlement is not None:
                hash64(settlement['profile'])
                for key in ('settled', 'safe'):
                    if settlement.get(key):
                        hash64(settlement[key]['block'])
                        hash64(settlement[key]['root'])
        except RuntimeError as exc:
            missing['position'] = str(exc)
    metrics = {}
    try:
        response = rpc.call('getMetrics', METRICS)
        process = response.get('processMetrics') or {}
        for key in ('residentSetSize', 'diskIoReadBytes', 'diskIoWriteBytes', 'diskIoReadPerSec', 'diskIoWritePerSec'):
            if process.get(key) is not None:
                value = process[key]
                require(type(value) in (int, float) and 0 <= value < float('inf'), 'invalid process metric')
                metrics[key] = value
        storage = (response.get('storageMetrics') or {}).get('storageSizeBytes')
        # RPC uses zero for an absent managed-root scan.
        if storage is not None and unsigned(storage):
            metrics['storageSizeBytes'] = storage
    except RuntimeError as exc:
        missing['metrics'] = str(exc)
    payments = None
    if destinations:
        payments = {address: [] for address in destinations}
        for entry in utxo_entries(rpc, destinations, 16):
            payments[entry['address']].append(entry)
    if read_generation(rpc)[0] != stamp:
        raise GenerationMoved('selected generation moved during observation')
    return dict(node=peer, genesis=genesis, params=params, epoch=stamp[5], tip=tip, daa=daa,
                readStartedNs=started, observedMonotonicNs=time.monotonic_ns(), metrics=metrics,
                settlement=settlement, position=market, destinations=payments,
                budgets=budgets, missing=missing, inventory=inventory)


def cli_finals(series):
    if series is None:
        return {}
    require(series['profileChecked'] is True, 'CLI profile not verified')
    result = {}
    for row in series['claims']:
        data = row.get('gc2Execution')
        if not data or data.get('finalDaa') is None:
            continue
        claim = hash64(row['claim'])
        require(claim not in result and hash64(data['finalMarker']) and hash64(data['g14Block']), 'duplicate or unbound Final')
        value = data['finalDaa']
        require(isinstance(value, str) and value.isascii() and value.isdigit(), 'invalid CLI final DAA')
        result[claim] = unsigned(int(value))
    return result


def summarize(samples, rows, series=None):
    last = samples[-1]
    require(rows[-1]['block'] == last['tip'] and rows[-1]['daa'] == last['daa'], 'terminal header differs')
    require(all(tuple(row[k] for k in ('node', 'genesis', 'params', 'epoch')) ==
                tuple(last[k] for k in ('node', 'genesis', 'params', 'epoch')) for row in samples), 'mixed node or import epoch')
    index = {r['block']: i for i, r in enumerate(rows)}
    require(len(index) == len(rows), 'duplicate history')
    missing = ['wallClockQualification', 'dummyAndForcedTicketExclusion', 'completeEligibleFinalCensus',
               'networkRecoveryCause', 'marketDeltaBytesAndKeys', 'candidateAndCompactionPeakBytes']
    finals = cli_finals(series)
    cli_claims = set(finals)
    if series is not None:
        require(series['genesis'] == last['genesis'] and series['sink'] in index, 'CLI receipts on another branch')
    for claim, row in last['budgets'].items():
        if row['provisional']:
            require(finals.get(claim, row['issuedDaa']) == row['issuedDaa'], 'Final and provisional issuance differ')
            finals[claim] = row['issuedDaa']
    require(all(a['daa'] <= b['daa'] for a, b in zip(rows, rows[1:])), 'non-monotone branch DAA')
    by_daa = defaultdict(list)
    for row in rows:
        by_daa[row['daa']].append(row)
    events = []
    for claim, daa in sorted(finals.items(), key=lambda item: (item[1], item[0])):
        matches = by_daa[daa]
        # A DAA can repeat, including just beyond either observation boundary.
        unique = len(matches) == 1 and rows[0]['daa'] < daa < rows[-1]['daa']
        events.append(dict(claim=claim, finalDaa=daa, source='seriesReceipts' if claim in cli_claims else 'provisionalIssuance',
                           block=matches[0]['block'] if unique else None,
                           headerTimestampMs=matches[0]['timestampMs'] if unique else None))
    intervals = []
    for a, b in zip(events, events[1:]):
        x, y = a['headerTimestampMs'], b['headerTimestampMs']
        intervals.append(dict(daa=b['finalDaa']-a['finalDaa'], headerMs=y-x if None not in (x, y) and y >= x else None))
    if not intervals or any(r['headerMs'] is None for r in intervals):
        missing.append('unambiguousFinalHeaderIntervals')
    settlement = last['settlement'] or {}
    prefix = (settlement.get('settled') or {}).get('block')
    suffix = len(rows)-1-index[prefix] if prefix in index and settlement.get('status') in ('provisional', 'settled') else None
    if suffix is None:
        missing.append('settledPrefixInWindow')
    if not last['budgets']:
        missing.append('execTxBudget')
    peaks = {}
    for key in ('residentSetSize', 'storageSizeBytes', 'diskIoReadPerSec', 'diskIoWritePerSec'):
        values = [s['metrics'][key] for s in samples if key in s['metrics']]
        peaks[key] = max(values, default=None)
        if len(values) != len(samples):
            missing.append(key)
    observed = [index.get(s['tip']) for s in samples]
    duration = last['observedMonotonicNs'] - samples[0]['observedMonotonicNs']
    linear = None not in observed and observed == sorted(observed)
    bps = (observed[-1]-observed[0])*1e9/duration if linear and duration > 0 else None
    if bps is None:
        missing.append('observedTipBps')
    # A sampled unchanged tip is only a lower bound. Neither timestamp
    # differences nor a polling outage identify a network failure or its cause.
    same_since = samples[0]
    longest = None
    for before, after in zip(samples, samples[1:]):
        require(after['observedMonotonicNs'] > before['observedMonotonicNs'], 'non-increasing observer clock')
        if after['tip'] == before['tip']:
            longest = max(longest or 0, after['observedMonotonicNs'] - same_since['observedMonotonicNs'])
        else:
            same_since = after
    if not linear:
        missing.append('linearSampleAncestry')
    stats = block_stats(rows)
    if stats['unknownRoleBlocks']:
        missing.append('continuousRecoveryRoles')
    return dict(schema=1, status='OBSERVATION_ONLY', qualifyingRuns=0, start=rows[0]['block'], tip=last['tip'],
                observedTipBps=bps, longestObservedUnchangedTipNs=longest, headerStats=stats, observedFinals=events, finalIntervals=intervals,
                terminalClaimBudgetTotals={k: sum(r[k] for r in last['budgets'].values()) for k in ('issued', *STAGES)}
                if last['budgets'] else None, suffixBlocks=suffix, sampledPeaks=peaks, unavailable=missing, samples=samples)


def selected_acceptance(rpc, path, *, preserve_order=False):
    """Require one explicit acceptance row per selected block, including empty rows."""
    cursor, seen, accepted = 0, set(), []
    while cursor < len(path)-1:
        page = rpc.call('getVirtualChainFromBlock', dict(startHash=path[cursor], includeAcceptedTransactionIds=True,
                                                        minConfirmationCount=None))
        added, entries = page['addedChainBlockHashes'], page['acceptedTransactionIds']
        require(page['removedChainBlockHashes'] == [] and isinstance(added, list) and added
                and isinstance(entries, list) and len(added) == len(entries), 'missing or reorged acceptance page')
        for block, entry in zip(added, entries):
            cursor += 1
            require(block == path[cursor] == entry['acceptingBlockHash'], 'acceptance branch differs')
            ids = entry['acceptedTransactionIds']
            require(isinstance(ids, list), 'missing accepted IDs')
            for txid in ids:
                require(hash64(txid) not in seen, 'duplicate accepted transaction')
                seen.add(txid)
            accepted.append(dict(acceptingBlockHash=block, acceptedTransactionIds=list(ids) if preserve_order else sorted(ids)))
            if cursor == len(path)-1:
                break  # The live sink may already be beyond the frozen endpoint.
    return accepted


def retained_assignments(rpc, last, schedule, *, retain_point=False):
    """Read declared slots only after timing. A moved selection invalidates this snapshot."""
    require(isinstance(schedule, list) and 1 <= len(schedule) <= 4096, 'invalid slot plan size')
    slots = {}
    for query in schedule:
        generation, rnd, slot = (unsigned(query[key]) for key in ('generation', 'round', 'slot'))
        require(str(slot) not in slots, 'duplicate global slot')
        point = hash64(last['tip'])
        response = rpc.call('getPalwFenceSchedule', dict(view='schedule-retained-slot',
                            key=f'{point}/{generation}/{rnd}/{slot}'))
        require(response['available'] is True and response['found'] is True
                and unsigned(response['nowDaa']) == last['daa'], 'retained SCHEDULE missing')
        data = json.loads(response['viewJson'])
        require(data['point'] == point and (unsigned(data['generation']), unsigned(data['round']),
                unsigned(data['slot'])) == (generation, rnd, slot), 'other SCHEDULE coordinates')
        state = data['state']
        require(unsigned(state['firstSlot']) <= slot < unsigned(state['endSlotExclusive']), 'out of round slot')
        for field in ('freezeBlock', 'creditSet', 'reservation', 'allocationPolicy'):
            hash64(state[field])
        slots[str(slot)] = dict(generation=generation, round=rnd, state=state)
        if retain_point:
            slots[str(slot)]['point'] = data['point']
    return slots


def removed_paths(rpc, samples, rows):
    """Ask the node which previously observed tips were actually disconnected."""
    canonical = {row['block'] for row in rows}
    superseded = {sample['tip'] for sample in samples} - canonical
    require(len(superseded) <= 256, 'too many unselected observations')
    changes = {}
    for old in sorted(superseded):
        page = rpc.call('getVirtualChainFromBlock', dict(startHash=old, includeAcceptedTransactionIds=False,
                                                        minConfirmationCount=None))
        removed = [hash64(x) for x in page['removedChainBlockHashes']]
        added = [hash64(x) for x in page['addedChainBlockHashes']]
        require(0 < len(removed) <= 4096 and old in removed and not canonical.intersection(removed)
                and len(removed) == len(set(removed)), 'old tip was not disconnected')
        # The live node can advance beyond the captured tip during the query.
        if rows[-1]['block'] in added:
            added = added[:added.index(rows[-1]['block'])+1]
        require(added and len(added) <= 4096 and all(x in canonical for x in added), 'replacement path changed')
        changes[old] = dict(removed=removed, added=added)
    return changes


def capture_latency(rpc, run, rows, last, maximum, conflict=None):
    require(2 <= len(rows) <= 4097, 'TX-09 capture outside short session bounds')
    domain = network_domain(rpc.call('getBlockDagInfo')['network'], last['genesis'])
    path = [row['block'] for row in rows]
    accepted = selected_acceptance(rpc, path)
    heads, orders, order_sources, reads = {}, {}, {}, 0
    # Scan the complete selected suffix, including outputs created and spent
    # between polls. Keep only dedicated destinations and the conflict input.
    credits = {address: [] for address in (last.get('destinations') or {})}
    spends = []
    if conflict:
        txid, index = conflict.split(':')
        require(index.isascii() and index.isdigit() and str(unsigned(int(index), 32)) == index,
                'invalid conflict outpoint index')
        conflict = dict(transactionId=hash64(txid), index=int(index))
    for row in accepted:
        tip = row['acceptingBlockHash']
        block = block_read(rpc, tip, transactions=True)
        heads[tip] = block_carriers(rpc, block, direct_only=True, domain=domain)
        # palw_exec_v2_augment adds carriers only to the in-memory reds.
        # getBlock reports stored GHOSTDAG sets, which omit these bodies.
        verbose = block['verboseData']
        sources = verbose['mergeSetBluesHashes'] + verbose['mergeSetRedsHashes'] + [h['block'] for h in heads[tip]]
        pending = set(row['acceptedTransactionIds'])
        for source in dict.fromkeys(sources):
            # A transaction may appear in several bodies. Acceptance alone
            # cannot then attribute a fill to one producer.
            reads += 1
            require(reads <= 16384, 'TX-09 merged body read limit')
            for tx in block_read(rpc, source, transactions=True)['transactions']:
                txid = hash64(tx['verboseData']['transactionId'])
                require(txid not in order_sources, 'ambiguous order carrier')
                if txid in pending:
                    pending.remove(txid)
                    if conflict:
                        for inp in tx['inputs']:
                            point = inp['previousOutpoint']
                            if (hash64(point['transactionId']), unsigned(point['index'], 32)) == (
                                    conflict['transactionId'], conflict['index']):
                                spends.append(dict(tx=txid, block=tip))
                    if credits:
                        for index, output in enumerate(tx['outputs']):
                            address = (output.get('verboseData') or {}).get('scriptPublicKeyAddress')
                            if address in credits:
                                credits[address].append(dict(tx=txid, index=index, block=tip, sompi=unsigned(output['value'])))
                                require(len(credits[address]) <= 16, 'unexpected number of dedicated outputs')
                    payload = tx['payload'].lower()
                    if payload.startswith(b'MOE3AM01'.hex()):
                        orders[txid] = payload
                        order_sources[txid] = source
        require(not pending, 'missing accepted transaction body')
    # Permit sink advancement, but reject endpoint loss or a different import.
    stamp, sink, genesis, params = read_generation(rpc)
    require((genesis, params, stamp[5], rpc.call('getInfo')['p2pId']) ==
            (last['genesis'], last['params'], last['epoch'], last['node']), 'capture session changed')
    history(rpc, sink, path[-1], maximum)
    return dict(run=run, history=rows, orders=orders, orderSources=order_sources, accepted=accepted,
                heads=heads, destinationOutputs=credits, conflictInput=conflict, conflictSpends=spends)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rpc', action='append', required=True)
    parser.add_argument('--report-dir', type=Path, help='new output directory for four parallel TX-09 observers')
    parser.add_argument('--start', type=hash64, required=True)
    parser.add_argument('--conflict-outpoint', help='TXID:INDEX dedicated to the planned competing spends')
    parser.add_argument('--lmc-destination', action='append', default=[], help='dedicated test address, public part only')
    parser.add_argument('--capture-latency', type=hash64, metavar='RUN_ID',
                        help='retain selected-chain acceptance, market deltas and anchored EXEC headers for TX-09')
    parser.add_argument('--claim', action='append', default=[], type=hash64)
    parser.add_argument('--position', nargs=2, type=hash64, metavar=('MODEL', 'OWNER'))
    parser.add_argument('--slot-plan', type=Path, help='TX-09 JSON array of SCHEDULE generation, round and slot')
    parser.add_argument('--series-receipts', type=Path)
    parser.add_argument('--samples', type=int, default=1)
    parser.add_argument('--interval', type=float, default=1)
    parser.add_argument('--max-blocks', type=int, default=21600)
    args = parser.parse_args()
    require(1 <= args.samples <= 10000 and 0 < args.interval <= 3600 and 1 <= args.max_blocks <= 100000,
            'invalid sampling bounds')
    require(len(set(args.lmc_destination)) == len(args.lmc_destination) <= 16, 'duplicate or too many destinations')
    require(not (args.lmc_destination or args.conflict_outpoint) or args.capture_latency,
            'destinations and conflict inputs require TX-09 capture')
    if args.conflict_outpoint:
        txid, index = args.conflict_outpoint.split(':')
        hash64(txid)
        require(index.isascii() and index.isdigit() and str(unsigned(int(index), 32)) == index,
                'invalid conflict outpoint index')
    require(bool(args.capture_latency) == bool(args.slot_plan), 'TX-09 requires a fixed slot plan')
    schedule = json.loads(args.slot_plan.read_bytes()) if args.slot_plan else None
    series = json.loads(args.series_receipts.read_bytes()) if args.series_receipts else None
    claims = list(dict.fromkeys([*args.claim, *cli_finals(series)]))
    require(len(claims) <= 256 and len(claims)*args.samples <= 50000, 'too many retained budget samples')
    require(len(args.rpc) == len(set(args.rpc)) and len(args.rpc) in (1, 4), 'expected one or four distinct endpoints')
    if len(args.rpc) == 1:
        require(args.report_dir is None, 'single-node mode writes to stdout')
        report = observe(args.rpc[0], args, claims, series, schedule)
    else:
        require(args.capture_latency and claims and args.position and args.lmc_destination and args.conflict_outpoint and args.report_dir,
                'four-node TX-09 needs a run, claims, position, destination, conflict outpoint and report directory')
        report = collect_four(args.rpc, args.report_dir, lambda address: observe(address, args, claims, series, schedule))
    print(json.dumps(report, allow_nan=False))


def collect_four(endpoints, directory, read):
    directory.mkdir(mode=0o700, exist_ok=False)

    def save(pair):
        i, endpoint = pair
        report = read(endpoint)
        sample0 = report['samples'][0]
        with (directory / f'node{i}.json').open('x', encoding='utf-8') as output:
            json.dump(report, output, allow_nan=False)
        return sample0['node'], (report['start'], sample0['genesis'], sample0['params'], report['latency']['run'])

    with ThreadPoolExecutor(max_workers=4) as pool:
        observers = list(pool.map(save, enumerate(endpoints)))
    require(len(observers) == len({node for node, _ in observers}) == 4
            and len({session for _, session in observers}) == 1, 'duplicate node or mixed session')
    result = dict(status='OBSERVATION_ONLY', qualifyingRuns=0, nodes=[node for node, _ in observers],
                  run=observers[0][1][-1])
    (directory / 'captured.json').write_text(json.dumps(result), encoding='utf-8')
    return result


def observe(endpoint, args, claims, series, schedule):
    host, port = endpoint.rsplit(':', 1)
    rpc = WsRpc(host, int(port))
    try:
        samples, discarded = [], 0
        for i in range(args.samples):
            if i:
                time.sleep(args.interval)
            for attempt in range(4):
                try:
                    samples.append(sample(rpc, claims, args.position, capture=bool(args.capture_latency),
                                          destinations=args.lmc_destination))
                    break
                except GenerationMoved:
                    discarded += 1
                    if attempt == 3:
                        raise
        slots = retained_assignments(rpc, samples[-1], schedule) if args.capture_latency else None
        rows = history(rpc, samples[-1]['tip'], args.start, args.max_blocks, capture=bool(args.capture_latency))
        report = summarize(samples, rows, series)
        report['discardedGenerations'] = discarded
        if args.capture_latency:
            report['latency'] = capture_latency(rpc, args.capture_latency, rows, samples[-1], args.max_blocks, args.conflict_outpoint)
            report['latency']['schedule'] = slots
            report['latency']['branchChanges'] = removed_paths(rpc, samples, rows)
        return report
    finally:
        rpc.close()


if __name__ == '__main__':
    main()
