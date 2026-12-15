"""Reconcile two consecutive paid attempts on a stopped Mac eight-node run.

python3 scripts/drills/testnet12_cycle_waits.py /path/to/runtime-eight-...
Host monotonic starts measure the interval. Node log times only localize waits.
A heartbeat log is not a selected-state, authorization or inclusion timestamp.
"""
import argparse
from datetime import datetime, timezone
import gzip
import hashlib
import io
import json
from pathlib import Path
import re

from testnet12_dag_miner import stopped_miners
from testnet12_public_capacity import EVENT, tcp_summary
from testnet12_dag_parallel import decimal, digest, distinct, number, require

TARGET_NS = 600_000_000_000
BEAT = re.compile(r'^(\S+ \S+) .*?\[palw-heartbeat-miner\] heartbeat #(\d+) ([0-9a-f]{128}) (.*)$')


# The same log is emitted by carriage/RPC and template preparation. Count
# observed lines in file order only. Do not interpret them as template CPU.
PARENT = re.compile(r'PALW V2 state tip stood at ([0-9a-f]{128}) while the template selected parent is '
                    r'([0-9a-f]{128}); re-derived the parent state over (\d+) reverted and (\d+) applied deltas')


def log_ns(text):
    stamp = datetime.fromisoformat(text)
    require(stamp.utcoffset() is not None, 'missing UTC offset')
    delta = stamp - datetime(1970, 1, 1, tzinfo=timezone.utc)
    return (delta.days * 86400 + delta.seconds) * 10**9 + delta.microseconds * 1000


def summarize(values):
    ordered = sorted(values)
    n = len(ordered)
    return dict(count=n, totalNs=sum(values), **{
        'p%dNs' % p: ordered[(p*n-1)//100] if n else None for p in (50, 95, 99, 100)})


# These messages have no claim or caller identifier. Attribute them only
# to half-open wall-clock windows on the node, never to a particular job.
PRODUCER = re.compile(r'^(\S+ \S+) \[WARN *\] \[palw-producer\] (.*)$')
STALE = ('holding: producer selected context unavailable: '
         'producer template/facts no longer match the selected parent and clock')
MISSING = 'no block template: local native context unavailable; virtual resolution was not completed:'


def producer_rows(events, lo, hi):
    rows = [(stamp, kind) for stamp, kind in events if lo <= stamp < hi]
    return dict(parentOrDaaChanged=sum(kind == 'changed' for _, kind in rows),
                localContextUnavailable=sum(kind == 'missing' for _, kind in rows))


def interval(attempts, utc, lines):
    require(len(attempts) == 2 and [a['slot'] for a in attempts] == [0, 1], 'need two ordered slots without retries')
    first, second = attempts
    for key in ('node', 'pid', 'bootId', 'network'):
        require(first[key] == second[key], 'different clock or process')
    for key in ('attemptId', 'executionAnchor', 'reservation'):
        require(first[key] != second[key], 'repeated attempt or anchor')
    elapsed = second['startNs'] - first['startNs']
    require(elapsed > 0, 'non-increasing occurrence clock')
    result = dict(intervalNs=elapsed, over600Count=int(elapsed > TARGET_NS), excessNs=max(0, elapsed-TARGET_NS),
                  utcMinusMonotonicNs=utc[1]-utc[0]-elapsed, anchorTiming=None)
    if utc[0] >= utc[1]:
        result['anchorTimingUnavailable'] = 'non-increasing UTC'
        return result
    beats, gaps, producer = [], [], []
    malformed = 0
    for line in lines:
        match = BEAT.match(line)
        if match:
            stamp, seq, block, role = match.groups()
            beats.append((log_ns(stamp), int(seq), block, role))
            gaps.append([])
        elif '[palw-producer]' in line:
            row = PRODUCER.match(line)
            if row and (row[2] == STALE or row[2].startswith(MISSING)):
                try:
                    producer.append((log_ns(row[1]), 'changed' if row[2] == STALE else 'missing'))
                except (ValueError, OverflowError):
                    malformed += 1
        elif gaps and 'while the template selected parent is' in line:
            parent = PARENT.search(line)
            if parent:
                gaps[-1].append(parent.groups())
    indices = [[i for i, beat in enumerate(beats) if beat[2] == a['executionAnchor']] for a in attempts]
    if any(len(ix) != 1 for ix in indices):
        result['anchorTimingUnavailable'] = 'missing or ambiguous heartbeat for an exact EXEC hash'
        return result
    left, right = (ix[0] for ix in indices)
    require(left < right, 'reversed EXEC log order')
    window = beats[left:right+1]
    groups = {k: [] for k in ('holdToGrant', 'grantToHold', 'other')}
    for a, b in zip(window, window[1:]):
        require(b[1] == a[1]+1 and b[0] >= a[0], 'gap or reversal in source log')
        group = 'other'
        if a[3].startswith('— holds the open slot,') and b[3].startswith('— granted:'):
            group = 'holdToGrant'
        elif a[3].startswith('— granted:') and b[3].startswith('— holds the open slot,'):
            group = 'grantToHold'
        groups[group].append(b[0]-a[0])
    waits = [at-beats[i][0] for at, i in zip(utc, (left, right))]
    if min(waits) < 0:
        result['anchorTimingUnavailable'] = 'heartbeat logged after start'
        return result
    rebuilds = gaps[left:right]
    rows = [row for gap in rebuilds for row in gap]
    by_count = [[], [], []]
    for gap, a, b in zip(rebuilds, window[:-1], window[1:], strict=True):
        by_count[min(len(gap), 2)].append(b[0]-a[0])
    observations = dict(logRows=len(rows), distinctTipParentPairs=len({row[:2] for row in rows}),
                        reverted=sum(int(row[2]) for row in rows), applied=sum(int(row[3]) for row in rows),
                        gapByRowCount={key: summarize(values)
                                       for key, values in zip(('zero', 'one', 'twoOrMore'), by_count)})
    producer_windows = dict(unavailable="invalid warning timestamp", malformed=malformed) if malformed else dict(
        betweenStarts=producer_rows(producer, *utc),
        fromAnchorToStart=[producer_rows(producer, beats[i][0], at) for i, at in zip((left, right), utc, strict=True)],
    )
    result['anchorTiming'] = dict(parentLogObservations=observations, producerWarningRows=producer_windows,
                                   logIntervalNs=window[-1][0]-window[0][0],
                                   logToStartUtcNs=waits, waitChangeNs=waits[1]-waits[0],
                                   gaps={k: summarize(v) for k, v in groups.items()})
    return result


def uploads(attempts, genesis, stderr):
    """Count miner-side attempts once per connection. Missing logs stay unknown."""
    if stderr is None:
        return None
    claims = {a['claim']: a for a in attempts if a['stage'] == 'qualified'}
    require(len(claims) == sum(a['stage'] == 'qualified' for a in attempts), 'ambiguous miner claim')
    seen = {}
    for line in stderr.splitlines():
        if EVENT.encode() not in line or not line.lstrip().startswith(b'{'):
            continue
        row = json.loads(line, object_pairs_hook=distinct)
        if row.get('event') != EVENT or row['operation'] != 'miner-provider-upload':
            continue
        a = claims.get(row['claim'])
        require(a and row['genesis'] == genesis and number(row['processId'], 1) == a['pid'],
                'unbound miner transfer')
        key = (a['slot'], number(row['startedUnixMs'], 1), row['local'], row['peer'])
        require(seen.setdefault(key, row) == row, 'ambiguous transfer record')
    return [dict(slot=a['slot'], claim=claim, transfers=tcp_summary(
                [row for row in seen.values() if row['claim'] == claim]))
            for claim, a in claims.items()]


def check_clock(utc_ns, mono_ns):
    # Diagnostic join tolerance only. Never changes the native 600 s decision.
    require(abs(utc_ns-mono_ns) <= 5_000_000 + mono_ns//2000, 'wall clock drift during observation')


def chain_progress(samples, utc, interval_ns):
    """Endpoint differences within one bound run. A sampled tip need not be a selected ancestor."""
    if len(samples) < 2:
        return dict(observed=False, reason='fewer than two in-window cuts')
    try:
        check_clock(utc[1] - utc[0], interval_ns)
        points = []
        for row in samples:
            chain = row['chain']
            at = number(row['observedUnixNs'])
            require(utc[0] <= at <= utc[1] and (not points or at > points[-1][0]), 'invalid cut time')
            points.append((at, number(chain['blue']), number(chain['daa']),
                           number(row['clock']['timestampMs']), number(row['nativeNodeAggregateResidentBytes'])))
    except (KeyError, TypeError, ValueError) as error:
        return dict(observed=False, reason=str(error))

    def segment(first, last):
        a, b = points[first], points[last]
        return dict(gaps=last-first, utcSpanNs=b[0]-a[0], blueDelta=b[1]-a[1], daaDelta=b[2]-a[2],
                    networkClockDeltaMs=b[3]-a[3], rssDeltaBytes=b[4]-a[4])

    last = len(points)-1
    # Split by number of sampled intervals. Report durations separately, without
    # extrapolating either end or assuming that every intervening block was observed.
    return dict(observed=True, samples=len(points), firstBlue=points[0][1], lastBlue=points[-1][1],
                firstDaa=points[0][2], lastDaa=points[-1][2],
                leadingUtcNs=points[0][0]-utc[0], trailingUtcNs=utc[1]-points[-1][0],
                largestGapNs=max(b[0]-a[0] for a, b in zip(points, points[1:])),
                regressions={key: sum(b[i] < a[i] for a, b in zip(points, points[1:]))
                             for i, key in enumerate(('blue', 'daa', 'networkClock'), 1)},
                overall=segment(0, last),
                halves=[segment(0, last//2), segment(last//2, last)] if last >= 2 else [])


def resource_cut(samples, kind, manifest, binding, utc):
    """Use UTC for the join only. Do not equate Darwin's different monotonic epochs."""
    require(kind in ('nodes', 'host') and utc[0] < utc[1], 'invalid sampling window')
    expected = {r['node']: r['pid'] for r in manifest}
    require(len(expected) == 8, 'missing process set')
    series, previous, prior_tick, prior_io, starts = {}, None, None, {}, {}
    coverage = missing = 0
    link = []
    for index, row in enumerate(samples):
        require(all(row[k] == v for k, v in binding.items()), 'wrong sampling session')
        end = number(row['unixNs'], 1)
        elapsed = number(row['elapsedNs'], 1)
        require(previous is None or end > previous, 'non-increasing UTC sample')
        if kind == 'nodes':
            require(number(row['sample']) == index+1 and len(row['nodes']) == 8 and
                    {number(n['node']): number(n['pid'], 1) for n in row['nodes']} == expected,
                    'node process or sequence changed')
            tick = number(row['monotonicNs'], 1)
            require(prior_tick is None or tick-prior_tick == elapsed, 'gap in node measurements')
            if previous is not None:
                check_clock(end-previous, elapsed)
            prior_tick = tick
            values = dict(rssBytes=0, cpuNs=0, diskReadBytes=0, diskWriteBytes=0)
            for n in row['nodes']:
                pid = n['pid']
                start = number(n['startMachTicks'], 1)
                require(starts.setdefault(pid, start) == start, 'process restarted')
                values['rssBytes'] += number(n['rssBytes'])
                values['cpuNs'] += number(n['userDeltaNs']) + number(n['systemDeltaNs'])
                for op in ('diskRead', 'diskWrite'):
                    total = number(n[op+'Bytes'])
                    delta = number(n[op+'DeltaBytes'])
                    require(total >= delta and prior_io.get((pid, op), total-delta) == total-delta, 'disk counter gap')
                    prior_io[pid, op] = total
                    values[op+'Bytes'] += delta
            # First snapshot has no recorded UTC. Never prorate intervals straddling either start.
            inside = previous is not None and utc[0] <= previous and end <= utc[1]
            if inside:
                coverage += elapsed
                values['cpuPercentOfOneCore'] = 100 * values['cpuNs'] / elapsed
        else:
            require(number(row['index']) == index and row['scope'] == 'whole host', 'wrong host sample')
            inside = utc[0] <= end-elapsed and end <= utc[1]
            values = {}
            if inside and 'missing' in row:
                missing += 1
            elif inside:
                gpu = row['gpuDevicePercent']
                require(type(gpu) in (int, float) and 0 <= gpu <= 100, 'bad GPU counter')
                values['gpuDevicePercent'] = gpu
                pair = (end, number(row['lo0RxBytes']), number(row['lo0TxBytes']))
                require(not link or all(x >= y for x, y in zip(pair, link[-1])), 'loopback counter reset')
                link.append(pair)
        previous = end
        if inside:
            for key, value in values.items():
                series.setdefault(key, []).append(value)
    require(previous is not None, 'sample file contains no bound observations')
    metrics = {}
    for key, values in series.items():
        ordered = sorted(values)
        metrics[key] = dict(count=len(values), **{'p%d' % q: ordered[(len(values)*q-1)//100] for q in (50, 95, 99, 100)})
        if key in ('cpuNs', 'diskReadBytes', 'diskWriteBytes'):
            metrics[key]['sum'] = sum(values)
    if kind == 'nodes':
        return dict(scope='eight node processes only', sampledNs=coverage, observed=bool(coverage), metrics=metrics,
                    meanCpuPercentOfOneCore=100*sum(series['cpuNs'])/coverage if coverage else None)
    instants = [utc[0], *(v[0] for v in link), utc[1]]
    return dict(maxGapNs=max(b-a for a, b in zip(instants, instants[1:])),
                scope='whole host, loopback endpoints span any gaps and directions overlap',
                observed=bool(link), observedSamples=len(link), missing=missing, metrics=metrics,
                loopback=None if len(link)<2 else dict(zip(('spanNs','rxBytes','txBytes'), (x-y for x,y in zip(link[-1],link[0])))))


def sample_rows(spec):
    path, sha = spec
    path = Path(path)
    require(path.is_file() and not path.is_symlink(), 'missing or indirect samples')
    with path.open('rb') as f:
        raw = f.read((48 << 20)+1)
    require(len(raw) <= 48 << 20 and hashlib.sha256(raw).hexdigest() == digest(sha, 64), 'unbound samples')
    with gzip.GzipFile(fileobj=io.BytesIO(raw)) if raw.startswith(b'\x1f\x8b') else io.BytesIO(raw) as stream:
        for index in range(7201):
            line = stream.readline(65537)
            if not line:
                return
            require(index < 7200 and len(line) <= 65536 and line.endswith(b'\n'), 'oversized or truncated observation')
            yield json.loads(line, object_pairs_hook=distinct)


def mac_resources(samples, nodes, binding, utc, session, closed_ns):
    """Join the original sampler stream by executable, active manifest, PIDs and session bounds."""
    hosts = []
    lower = number(session['originUnixNs'], 1)
    upper = min(closed_ns, number(session['absoluteStopUnixNs'], 1))
    require(lower <= utc[0] < utc[1] <= upper, 'attempts outside sampler session')

    def checked():
        previous_host = None
        for row in samples:
            for key in ('sourceCommit', 'genesis'):
                require(key not in row or row[key] == session[key], 'conflicting sampler identity')
            timestamp = number(row['unixNs'], 1)
            require(lower <= timestamp <= upper and (previous_host is None or previous_host < timestamp),
                    'sample outside session or interleaved with host observation')
            if 'host' in row:
                host = row['host']
                require(isinstance(host, dict) and 'index' not in host, 'unexpected host record')
                previous_host = number(host['unixNs'], 1)
                require(timestamp <= previous_host-number(host['elapsedNs'], 1) and previous_host <= upper,
                        'host sample outside session')
                hosts.append(dict(host, index=len(hosts)))
            yield row

    cuts = {'nodes': resource_cut(checked(), 'nodes', nodes, binding, utc)}
    if hosts:
        cuts['host'] = resource_cut(hosts, 'host', nodes, {}, utc)
    return cuts


def report(runtime, node_samples=None, host_samples=None, mac_samples=None):
    source = runtime/'ordinary-workers'
    base = stopped_miners(source)
    inputs = {'ordinary-workers/'+k: v for k, v in base['inputs'].items()}

    def read(path, limit=4 << 20):
        require(not path.is_symlink() and path.is_file(), 'missing or indirect evidence file')
        with path.open('rb') as f:
            data = f.read(limit+1)
        require(len(data) <= limit, 'excessive input size')
        name = str(path.relative_to(runtime.parent))
        if path.is_relative_to(runtime):
            name = str(path.relative_to(runtime))
        sha = hashlib.sha256(data).hexdigest()
        require(inputs.setdefault(name, sha) == sha, 'input changed during analysis')
        return data

    def load(path):
        return json.loads(read(path), object_pairs_hook=distinct)

    closure, = runtime.glob('closure-*.json')
    closed = load(closure)
    require(closed['remainingNativePids'] == [] and closed['errors'] == [], 'unclean closure')
    started = load(source/'observed-starts-2.json')
    require(started['genesis'] == base['genesis'] and started['clock'] == 'CLOCK_MONOTONIC'
            and started['targetSeconds'] == 600, 'inconsistent observation')
    nodes = load(runtime/'active-processes.json')
    binary = load(source/'manifest.json')['nodeBinary']
    require(len(nodes) == 8 and {n['node'] for n in nodes} == set(range(8))
            and all(n['binarySha256'] == binary['sha256'] and n['executable'] == binary['path'] for n in nodes),
            'active node set differs from manifest')
    pids = {str(number(n['pid'], 1)) for n in nodes}
    require(len(pids) == 8, 'duplicate native process')
    attempts = base['attempts']
    utc, processes = [], set()
    for a, job in zip(attempts, started['jobs'], strict=True):
        name = job['source']
        require(name == Path(name).name and 'timing/'+name in base['inputs'], 'unknown telemetry')
        event = json.loads(read(source/'timing'/name).splitlines()[number(job['sequence'], 1)-1], object_pairs_hook=distinct)
        require(event['kind'] == 'inference_started' and event['attempt_id'] == a['attemptId']
                and event['execution_anchor'] == a['executionAnchor'] and a['bootId'] == started['bootId']
                and a['reservation'] == job['job'] and a['pid'] == job['processId'] and a['slot'] == job['slot']
                and a['startNs'] == job['firstInferenceStartNs'] == decimal(event['host_monotonic_ns']),
                'observation does not bind the native attempt')
        instance = event['process_start_identity']['process_instance']
        require(instance == event['observer_session_id'], 'worker and telemetry identities differ')
        processes.add(instance)
        utc.append(decimal(event['utc_unix_ns']))
    require(len(processes) == 1, 'worker process changed during cycle')
    end = number(closed['observedUnixNs'])
    require(end >= max(utc), 'closure predates inference')
    timing = interval(attempts, utc, read(runtime.parent/'node-1/node.log', 128 << 20).decode().splitlines())
    require(timing['intervalNs'] == started['intervalNs'] and started['within600Seconds'] is (not timing['over600Count']),
            'stored timing inconsistent')
    index = re.fullmatch(r'miner-([0-9]+)', attempts[0]['node'])
    require(index is not None, 'unknown worker name')
    stderr = source / f'worker-{index[1]}.stderr'
    transfers = uploads(attempts, base['genesis'], read(stderr, 16 << 20)
                        if stderr.exists() or stderr.is_symlink() else None)
    rss, in_window, previous_sample = [], [], 0
    for line in read(runtime/'resources-and-native-cuts.ndjson', 32 << 20).splitlines():
        row = json.loads(line, object_pairs_hook=distinct)
        observed = number(row['observedUnixNs'])
        require(previous_sample < observed <= end, 'unordered resource samples or stale closure')
        previous_sample = observed
        if utc[0] < utc[1] and utc[0] <= observed <= utc[1]:
            values = row['nativeNodeResidentBytes']
            require(row['clock']['genesis'] == base['genesis'] and set(values) == pids
                    and sum(number(n) for n in values.values()) == row['nativeNodeAggregateResidentBytes'],
                    'resource sample changed genesis, process set or total')
            rss.append(row['nativeNodeAggregateResidentBytes'])
            in_window.append(row)
    cuts = {}
    if mac_samples is not None:
        require(node_samples is None and host_samples is None, 'cannot mix raw and split samples')
        session = load(runtime.parent/'one-shot-start.json')
        require(all(session[k] == base[k] for k in ('sourceCommit', 'genesis')), 'wrong sampler session')
        bound = dict(binarySha256=binary['sha256'], manifestSha256=inputs['active-processes.json'])
        for kind, cut in mac_resources(sample_rows(mac_samples), nodes, bound, utc, session, end).items():
            cuts[kind] = dict(sha256=mac_samples[1], **cut)
    for kind, spec in [('nodes', node_samples), ('host', host_samples)]:
        if spec is not None:
            binding = dict(sourceCommit=base['sourceCommit'], genesis=base['genesis'],
                           manifestSha256=inputs['active-processes.json'])
            if kind == 'nodes':
                binding['binarySha256'] = binary['sha256']
            cut = resource_cut(sample_rows(spec), kind, nodes, binding, utc)
            cuts[kind] = dict(sha256=spec[1], **cut)
    if cuts:
        check_clock(utc[1]-utc[0], timing['intervalNs'])
    for kind, cut in cuts.items():
        span = cut['sampledNs'] if kind == 'nodes' else (cut['loopback'] or {}).get('spanNs', 0)
        require(span <= timing['intervalNs'], 'resource span exceeds monotonic inference interval')
        cut['uncoveredNs' if kind == 'nodes' else 'outsideLoopbackSpanNs'] = timing['intervalNs']-span
    return dict(diagnosticOnly=True, qualification=False, resources=cuts, nodeSha256=digest(binary['sha256'], 64),
                genesis=base['genesis'], sourceCommit=base['sourceCommit'], clockMode=base['clockMode'],
                workerSha256=base['workerSha256'], attempts=attempts, timing=timing, minerUploads=transfers, inputs=inputs,
                sampledChainProgress=chain_progress(in_window, utc, timing['intervalNs']),
                rssSamples=len(rss), peakSampledEightNodeRssBytes=max(rss, default=None))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('runtime', type=Path)
    parser.add_argument('--node-samples', nargs=2, metavar=('FILE', 'SHA256'))
    parser.add_argument('--host-samples', nargs=2, metavar=('FILE', 'SHA256'))
    parser.add_argument('--mac-samples', nargs=2, metavar=('FILE', 'SHA256'),
                        help='raw palw_macos_node_samples.py stream including optional host observations')
    args = parser.parse_args()
    print(json.dumps(report(args.runtime.resolve(strict=True), args.node_samples, args.host_samples, args.mac_samples),
                     indent=2, allow_nan=False))
