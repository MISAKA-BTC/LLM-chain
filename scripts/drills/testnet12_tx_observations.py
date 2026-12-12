"""Read-only RFC-0020 TX-04/05/08 observations. Never issues a qualification.

Example: python3 scripts/drills/testnet12_tx_observations.py --rpc 127.0.0.1:26314
    --start BLOCK --claim CLAIM --position MODEL OWNER --samples 10 --interval 1

--series-receipts accepts the selected CLI series_award_receipts.rs JSON. Use a
retained start block earlier than the first Final. Header times are chain clocks.
A permit is counted only from the native budget, never from an algorithm ID.
"""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import time

from misaka_wrpc_json import WsRpc
from protected_claim_observation import block_read, consensus_params_id, hash64, require, unsigned
from rfc12_acceptance_observe import context

ROLES = {1: 'base', 2: 'base', 3: 'base', 4: 'llm', 5: 'ollama', 6: 'palw',
         7: 'receipt', 8: 'heartbeat', 9: 'exec', 10: 'round'}
STAGES = ('consumed', 'reserved', 'invalidated', 'expired', 'unreserved')
METRICS = dict(processMetrics=True, connectionMetrics=False, bandwidthMetrics=False,
               consensusMetrics=False, storageMetrics=True, customMetrics=False)


def history(rpc, tip, start, maximum):
    """Walk the execution branch, inclusive of the start as a timing baseline."""
    seen, rows = set(), []
    while True:
        require(tip not in seen and len(rows) <= maximum, 'cycle or start outside bounded history')
        seen.add(tip)
        block = block_read(rpc, tip)
        header = block['header']
        algo = unsigned(header['powAlgoId'], 8)
        rows.append(dict(block=tip, timestampMs=unsigned(header['timestamp']), daa=unsigned(header['daaScore']),
                         algo=algo, role=ROLES.get(algo, 'unknown')))
        if tip == start:
            return rows[::-1]
        if unsigned(header['version'], 16) == 3:
            tip = hash64(header['gc2Extension']['securityParent'])
        else:
            require('gc2Extension' not in header, 'unexpected versioned parent')
            tip = hash64(block['verboseData']['selectedParentHash'])


def block_stats(rows):
    """Intervals are elapsed header time, including the baseline's first gap."""
    roles = Counter(row['role'] for row in rows[1:])
    count = len(rows) - 1
    times = [r['timestampMs'] for r in rows]
    gaps = [b-a for a, b in zip(times, times[1:])]
    ordered = all(g >= 0 for g in gaps)
    elapsed = times[-1] - times[0]
    heartbeat = [row['timestampMs'] for row in rows if row['role'] == 'heartbeat']
    recovery_start, recoveries = None, []
    for row in rows[1:]:
        if row['role'] in ('base', 'heartbeat') and recovery_start is None:
            recovery_start = row
        elif row['role'] in ('palw', 'exec') and recovery_start is not None:
            recoveries.append(dict(firstRecoveryBlock=recovery_start['block'], nextPalwOrExec=row['block'],
                                   headerGapMs=row['timestampMs']-recovery_start['timestampMs'] if ordered else None))
            recovery_start = None
    return dict(blocks=count, roleCounts=dict(roles), roleShares={k: n/count for k, n in roles.items()},
                headerBps=count*1000/elapsed if elapsed > 0 and ordered else None,
                maximumHeaderGapMs=max(gaps, default=None) if ordered else None,
                maximumHeartbeatHeaderGapMs=max((b-a for a, b in zip(heartbeat, heartbeat[1:])), default=None) if ordered else None,
                recoverySequences=recoveries, openRecoveryStart=recovery_start and recovery_start['block'],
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


def sample(rpc, claims, position):
    stamp, tip, genesis, params = read_generation(rpc)
    peer = rpc.call('getInfo')['p2pId']
    require(isinstance(peer, str) and peer, 'missing node identity')
    daa = unsigned(block_read(rpc, tip)['header']['daaScore'])
    missing, budgets = {}, {}
    for claim in claims:
        try:
            row = budget(rpc, tip, daa, claim)
            if row is None:
                missing[claim] = 'no budget at selected point'
            else:
                budgets[claim] = row
        except RuntimeError as exc:
            missing[claim] = str(exc)
    for key in ('budget', 'finalId'):
        require(len({r[key] for r in budgets.values()}) == len(budgets), 'duplicate permit source')
    settlement = None
    if position:
        model, owner = position
        try:
            p = rpc.call('getMoe3Position', dict(parent=tip, model=model, owner=owner, spender=owner, bondTxid='', bondIndex=0))
            require(p['parent'] == tip and p['model'] == model, 'position context differs')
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
    if read_generation(rpc)[0] != stamp:
        raise GenerationMoved('selected generation moved during observation')
    return dict(node=peer, genesis=genesis, params=params, epoch=stamp[5], tip=tip, daa=daa,
                observedMonotonicNs=time.monotonic_ns(), metrics=metrics, settlement=settlement,
                budgets=budgets, missing=missing)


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
    return dict(schema=1, status='OBSERVATION_ONLY', qualifyingRuns=0, start=rows[0]['block'], tip=last['tip'],
                observedTipBps=bps, longestObservedUnchangedTipNs=longest, headerStats=block_stats(rows), observedFinals=events, finalIntervals=intervals,
                terminalClaimBudgetTotals={k: sum(r[k] for r in last['budgets'].values()) for k in ('issued', *STAGES)}
                if last['budgets'] else None, suffixBlocks=suffix, sampledPeaks=peaks, unavailable=missing, samples=samples)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rpc', required=True)
    parser.add_argument('--start', type=hash64, required=True)
    parser.add_argument('--claim', action='append', default=[], type=hash64)
    parser.add_argument('--position', nargs=2, type=hash64, metavar=('MODEL', 'OWNER'))
    parser.add_argument('--series-receipts', type=Path)
    parser.add_argument('--samples', type=int, default=1)
    parser.add_argument('--interval', type=float, default=1)
    parser.add_argument('--max-blocks', type=int, default=21600)
    args = parser.parse_args()
    require(1 <= args.samples <= 10000 and 0 < args.interval <= 3600 and 1 <= args.max_blocks <= 100000,
            'invalid sampling bounds')
    series = json.loads(args.series_receipts.read_bytes()) if args.series_receipts else None
    claims = list(dict.fromkeys([*args.claim, *cli_finals(series)]))
    require(len(claims) <= 256 and len(claims)*args.samples <= 50000, 'too many retained budget samples')
    host, port = args.rpc.rsplit(':', 1)
    rpc = WsRpc(host, int(port))
    try:
        samples, discarded = [], 0
        for i in range(args.samples):
            if i:
                time.sleep(args.interval)
            for attempt in range(4):
                try:
                    samples.append(sample(rpc, claims, args.position))
                    break
                except GenerationMoved:
                    discarded += 1
                    if attempt == 3:
                        raise
        rows = history(rpc, samples[-1]['tip'], args.start, args.max_blocks)
        report = summarize(samples, rows, series)
        report['discardedGenerations'] = discarded
        print(json.dumps(report, allow_nan=False))
    finally:
        rpc.close()


if __name__ == '__main__':
    main()
