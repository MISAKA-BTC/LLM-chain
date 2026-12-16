"""Summarize loopback RPC measurements during one isolated T12 body replay.

Round trip times include serialization and scheduling, not the WebSocket handshake.
Calls use separate clients and are not one atomic read. No completion verdict.
"""
from collections import Counter, defaultdict
import json

from palw_holder_metrics import describe
from testnet12_ibd_trace import require

METHODS = ('getServerInfo', 'getBlockDagInfo', 'getPalwNodeStatus', 'getSyncStatus', 'getMetrics')


def number(value):
    require(type(value) is int and 0 <= value < 2**64, 'invalid unsigned counter')
    return value


def summarize(rows, *, expected, pid, start_ticks, pin):
    require(number(expected) and number(pid) and number(start_ticks), 'empty plan or process identity')
    times, failures, incomplete = defaultdict(list), Counter(), Counter()
    samples, storage, epochs, points = [], [], set(), set()
    overlap = unmeasured = synced = disagree = missing_pair = last_end = rounds = 0
    for row in rows:
        require(number(row['round']) == rounds < expected and number(row['pid']) == pid
                and number(row['startTicks']) == start_ticks, 'mixed, repeated or reordered sample')
        probes = row['probes']
        require(set(probes) == set(METHODS), 'missing probe record')
        answers, starts, ends = {}, [], []
        for name, obs in probes.items():
            start, end = number(obs['start']), number(obs['end'])
            require(last_end < start <= end, 'bad observation interval')
            if 'error' in obs:
                failures[name] += 1
                continue
            call = number(obs['startCall'])
            require(start <= call <= end, 'bad RPC interval')
            starts.append(call)
            ends.append(end)
            missing = obs['missing']
            require(isinstance(missing, list) and isinstance(obs['values'], dict)
                    and not set(missing).intersection(obs['values']), 'conflicting fields')
            if name == 'getMetrics' and 'storageMetrics' in obs['values'] and obs['values']['storageMetrics'] is None:
                missing = [*missing, 'storageMetrics']
            if missing:
                incomplete[name] += 1
                if name != 'getMetrics' or missing != ['storageMetrics']:
                    continue
            else:
                times[name].append(end - call)
            answers[name] = obs['values']
        rounds += 1
        last_end = max(p['end'] for p in probes.values())
        overlap += len(starts) == len(METHODS) and max(starts) < min(ends)
        if 'getServerInfo' in answers:
            require(answers['getServerInfo']['networkId'] == 'testnet-12', 'wrong network')
        if 'getBlockDagInfo' in answers:
            dag = answers['getBlockDagInfo']
            require(dag['network'] == 'testnet-12', 'wrong DAG network')
            points.add(dag['pruningPointHash'])
        if 'getPalwNodeStatus' in answers:
            status = answers['getPalwNodeStatus']
            require((status['genesisHash'], status['consensusParamsId'], status['consensusScheduleId']) ==
                    (pin['genesis'], pin['params'], pin['schedule']), 'wrong profile')
            require(status['importSessionAvailable'] is True and status['pruningImportStable'] is True
                    and status['importSessionPhase'] == 'idle', 'expected stable imported database')
            epochs.add(number(status['importSessionEpoch']))
            require(len(epochs) == 1, 'import generation changed')
        flags = [answers[m]['isSynced'] for m in ('getServerInfo', 'getSyncStatus') if m in answers]
        require(all(type(v) is bool for v in flags), 'bad sync flag')
        missing_pair += len(flags) < 2
        synced += len(flags) == 2 and all(flags)
        disagree += len(flags) == 2 and flags[0] != flags[1]
        if 'getMetrics' in answers:
            metrics = answers['getMetrics']
            require('storageMetrics' in metrics or probes['getMetrics']['missing'] == ['storageMetrics'],
                    'unreported storage omission')
            disk = metrics.get('storageMetrics')
            if disk is None:
                unmeasured += 1
            else:
                storage.append(number(disk['storageSizeBytes']))
            c = metrics['consensusMetrics']
            bodies, chain, daa = (number(c[k]) for k in ('nodeBodiesProcessedCount', 'nodeChainBlocksProcessedCount',
                                                         'networkVirtualDaaScore'))
            require(not samples or (bodies >= samples[-1]['bodies'] and chain >= samples[-1]['chain']),
                    'processing counters reset')
            samples.append(dict(bodies=bodies, chain=chain, virtualDaa=daa))
    require(rounds > 0, 'no observations')
    return dict(scope='isolated RPC observations during replay', rounds=rounds, missingRounds=expected-rounds,
                allFiveCallsOverlapped=overlap, errors=dict(failures), incompleteFields=dict(incomplete),
                completeMeasurements=(rounds == expected and not failures and not incomplete),
                completeRpcNs={name: describe(times[name]) for name in METHODS},
                bothSyncedRounds=synced, differingSyncRounds=disagree, missingSyncPairs=missing_pair,
                importEpochs=sorted(epochs),
                pruningPoints=sorted(points), sampledStorageBytes=describe(storage), unmeasuredStorage=unmeasured,
                zeroStorage=storage.count(0), firstMetrics=samples[0] if samples else None,
                lastMetrics=samples[-1] if samples else None)


if __name__ == '__main__':
    import argparse
    from pathlib import Path
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('observations', type=Path)
    parser.add_argument('source_pin', type=Path)
    for arg in ('pid', 'start-ticks', 'expected'):
        parser.add_argument('--' + arg, type=int, required=True)
    args = parser.parse_args()
    with args.observations.open() as stream:
        result = summarize(map(json.loads, stream), expected=args.expected, pid=args.pid,
                           start_ticks=args.start_ticks, pin=json.loads(args.source_pin.read_bytes()))
    print(json.dumps(result, indent=2))
    if not result['completeMeasurements']:
        raise SystemExit(1)
