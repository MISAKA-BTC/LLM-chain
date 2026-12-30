"""Offline four-node comparison for the fixed PLANS.md Mainnet P0 matrix.

See mainnet_parallel_compare.md for the evidence format and decision rules.
No local microbenchmark or process-wide disk counter substitutes for a run.
"""
import argparse
import json
import re
from fractions import Fraction
from itertools import product
from pathlib import Path
from statistics import median

BASE = 'd8958f7423206d943c6be9db3f6638ce3a269cbd'
T12_BASE = '6ba440861628b9420ab12abfb0170c57a97ae126'
T12_ROOTS = ('utxo', 'accounting', 'deadlines')
TARGETS = 'tb1 g14 panel p2p mining court settlement bft market signatures db'.split()
FAULTS = ('delay', 'reverse', 'disconnect')
REPEATS = range(1, 6)
LOADS = (1, 4)
CASES = tuple(product(TARGETS, LOADS, FAULTS))
US = 1_000_000
ROOTS = ('selected', 'state', 'reservations', 'obligations', 'settlement')
TOTALS = ('cpu_us', 'tx_bytes', 'rx_bytes', 'db_read_bytes', 'db_write_bytes')
PEAKS = ('cpu_peak_bp', 'rss_peak_bytes', 'connections_peak', 'queue_peak')
NOISE = {'cpu_us', 'cpu_peak_bp', 'rss_peak_bytes'}
PLAN = {'arch': 'arm64', 'cpus': 10, 'memory_bytes': 32 << 30, 'duration_s': 60,
        'fault_at_us': 10 * US, 'delay_us': 100_000}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def number(value, field, minimum=0):
    require(type(value) is int and minimum <= value < 2**64, f'invalid {field}')
    return value


def digest(value, length=64):
    require(type(value) is str and re.fullmatch(f'[0-9a-f]{{{length}}}', value)
            and value.strip('0'), f'expected nonzero lowercase {length}-digit hex digest')
    return value


def unique(pairs):
    result = {}
    for name, value in pairs:
        require(name not in result, f'duplicate JSON field {name}')
        result[name] = value
    return result


def load(path):
    def reject(value):
        raise ValueError(f'non-integer measurement {value}')
    return json.loads(Path(path).read_bytes(), object_pairs_hook=unique, parse_float=reject, parse_constant=reject)


def header(doc, serial, t12=None):
    require(doc['schema'] == ('t12-parallel-v2' if t12 else 'mainnet-parallel-v1'), 'schema')
    source = digest(doc['commit'], 40)
    if t12 == 'width':
        require(source != T12_BASE, 'width comparison requires the fixed candidate')
    else:
        require((source == (T12_BASE if t12 else BASE)) == serial, 'baseline or candidate commit')
    digest(doc['binary_sha256'])
    return validate_setup(doc['setup'])


def validate_setup(setup):
    for k, expected in PLAN.items():
        require(type(setup[k]) is type(expected) and setup[k] == expected, k)
    for k in ('hardware_sha256', 'limits_sha256', 'profile_sha256', 'instrumentation_sha256'):
        digest(setup[k])
    fleet = setup['nodes']
    require(type(fleet) is list and len(fleet) == 4 and
            all(type(x) is str and x.strip() and '/' not in x for x in fleet)
            and len(set(fleet)) == 4 and 'fleet' not in fleet, 'expected four unique nodes')
    limits = setup['limits']
    for k in PEAKS:
        number(limits[k], k, 1)
    require(limits['cpu_peak_bp'] <= 100_000 and limits['rss_peak_bytes'] <= 32 << 30, 'host capacity')
    require(set(setup['parallelism']) == set(TARGETS), 'target parallelism')
    for value in setup['parallelism'].values():
        number(value, 'parallelism', 1)
    require(max(setup['parallelism'].values()) > 1, 'no concurrent configuration')
    return setup


def index(doc, serial, evidence):
    trials = {}
    require(type(doc['runs']) is list, 'runs')
    for row in doc['runs']:
        target, load_rate = row['target'], number(row['pairs_per_s'], 'pairs_per_s')
        key = (target, load_rate, row['fault'], number(row['repeat'], 'repeat'))
        require(key[:3] in CASES and key[3] in REPEATS and key not in trials, f'invalid/duplicate trial {key}')
        require(number(row['parallelism'], 'parallelism') ==
                (1 if serial else doc['setup']['parallelism'][target]), f'{key} incorrect parallelism')
        raw = digest(row['evidence_sha256'])
        require(raw not in evidence, f'{key} reused raw evidence')
        evidence.add(raw)
        trials[key] = row
    require(len(trials) == len(CASES)*len(REPEATS), f'incomplete matrix ({len(trials)} runs)')
    return trials


def workload(row, rate):
    elapsed = number(row['observed_us'], 'observation including drain', 60*US)
    require(number(row['remaining'], 'remaining') == 0, 'unfinished work')
    require(row['fault_observed'] is True and row['recovered'] is True, 'fault or recovery unobserved')
    events = row['events']
    require(type(events) is list and len(events) == 120*rate, 'missing pair or wrong input rate')
    latencies, waits, rejected, misses = [], [], set(), set()
    drained = 60*US
    for i, item in enumerate(events):
        require(type(item) is list and len(item) == 3, 'event shape')
        wait, latency, missed = item
        require(type(missed) is bool, 'deadline observation')
        if missed:
            misses.add(i)
        if wait is None:
            require(latency is None, 'invalid rejection')
            rejected.add(i)
            continue
        require(number(wait, 'wait') <= number(latency, 'latency', 1)
                <= elapsed - (i//2)*(US//rate), 'event outside observation')
        drained = max(drained, (i//2)*(US//rate) + latency)
        waits.append(wait)
        latencies.append(latency)
    require(elapsed == drained, 'observation must cover exactly the load and drain')
    pair = 20*rate
    require(not rejected.intersection((pair, pair+1)), 'delayed or independent control was rejected')
    require(events[pair][1] >= PLAN['delay_us'], 'fault did not delay first item')
    require(number(row['completed'], 'completed') == len(latencies)
            and number(row['rejected'], 'rejected') == len(rejected)
            and number(row['offered'], 'offered') == len(events)
            and number(row['deadline_misses'], 'deadline_misses') == len(misses), 'work counters differ')
    latencies.sort()
    def pct(p):
        return latencies[(len(latencies)*p+99)//100-1]
    return {
        'offered': len(events), 'completed': len(latencies), 'rejected': len(rejected),
        'deadline_misses': len(misses), 'remaining': 0, 'max_wait_us': max(waits),
        'p95_us': pct(95), 'p99_us': pct(99), 'control_wait_us': events[pair+1][0],
        'observed_us': elapsed, 'palw_per_s': Fraction(number(row['palw_completed'], 'palw_completed', 1)*US, elapsed),
    }, rejected, misses


def measurements(row, setup, t12=None):
    fleet = setup['nodes']
    nodes = row['nodes']
    require(type(nodes) is dict and set(nodes) == set(fleet), 'fleet changed')
    phases = ['drained']
    if row['target'] == 'db':
        phases.extend(['restart', 'reorg', 'pruned_ibd'])
        if t12:
            phases.append('archival_ibd')
    roots_required = ROOTS + T12_ROOTS if t12 else ROOTS
    totals = TOTALS + ('verification_units',) if t12 else TOTALS
    reference, journals = None, {}
    values, sums = {}, dict.fromkeys(totals, 0)
    for name in fleet:
        node = nodes[name]
        require(node['limits_respected'] is True and node['continuous'] is True, f'{name} limit or coverage')
        require(number(node['journal_missing'], 'journal_missing') == 0
                and number(node['journal_duplicates'], 'journal_duplicates') == 0, f'{name} journal')
        journals[name] = digest(node['journal_root'], 128)
        roots = {p: tuple(digest(node['points'][p][k], 128) for k in roots_required) for p in phases}
        if reference is None:
            reference = roots
        require(reference == roots, f'{name} selected point, state or obligations differ')
        for key in totals + PEAKS:
            value = number(node[key], key, 1 if key in NOISE else 0)
            values[f'{name}/{key}'] = value
            if key in PEAKS:
                require(value <= setup['limits'][key], f'{name} exceeds {key}')
            else:
                sums[key] += value
        require(node['cpu_us']*10_000 <= node['cpu_peak_bp']*row['observed_us'], f'{name} CPU counters')
    if t12 and row['target'] == 'signatures':
        require(sums['verification_units'] > 0, 'no signature verification observed')
    for key, value in sums.items():
        values[f'fleet/{key}'] = value
    for key, value in list(values.items()):
        if key.split('/')[1] in totals:
            values[key+'/completion'] = Fraction(value, row['completed'])
    return values, (reference, journals)


def evaluate(base, candidate, t12=None):
    require(t12 in (None, 'width', 'delta'), 'unknown comparison')
    setup = header(base, True, t12)
    require(header(candidate, False, t12) == setup, 'changed hardware, profile, limits or measurement setup')
    if t12 == 'width':
        require(base['commit'] == candidate['commit'] and base['binary_sha256'] == candidate['binary_sha256'],
                'width comparison changed executable')
    else:
        require(base['binary_sha256'] != candidate['binary_sha256'], 'same binary for both sources')
    if t12:
        require(all(setup['parallelism'][k] > 1 for k in ('signatures', 'db', 'p2p')), 'missing parallel control')
    return compare_runs(base, candidate, serial=t12 != 'delta', extended=bool(t12))


def compare_runs(base, candidate, *, serial, extended):
    """Compare validated, identically configured documents after protocol-specific pin checks."""
    setup = base['setup']
    seen = set()
    tables = [index(base, serial, seen), index(candidate, False, seen)]
    failures, unstable, report = [], [], []
    controls, expected, inputs = {}, {}, {}
    for case in CASES:
        samples = [[], []]
        for repeat in REPEATS:
            key = (*case, repeat)
            before, after = (table[key] for table in tables)
            for field in ('input_sha256', 'fault_schedule_sha256', 'initial_state_sha256'):
                require(digest(before[field]) == after[field], f'{key} mismatched {field}')
            pinned = (before['input_sha256'], before['initial_state_sha256'], before['fault_schedule_sha256'])
            require(inputs.setdefault(case[:2], pinned[:2]) == pinned[:2], f'{key} input changed across fault modes')
            require(controls.setdefault(case, pinned) == pinned, f'{key} repetition changed inputs')
            reference = None
            for side, row in enumerate((before, after)):
                try:
                    work, rejected, misses = workload(row, case[1])
                    resources, state = measurements(row, setup, extended)
                except (KeyError, TypeError, ValueError) as exc:
                    raise ValueError(f'{key} side={side} {exc}') from exc
                if side == 0:
                    # Identical consensus input must reproduce the same result
                    # under different response orders and repeats.
                    replay = (case[0], pinned[0], pinned[1])
                    require(expected.setdefault(replay, state) == state, f'{key} unstable sequential result')
                    reference = (state, rejected, misses)
                else:
                    require(20*case[1]+1 not in misses, f'{key} missed control deadline')
                    require(reference[0] == state, f'{key} roots or local journals differ')
                    require(rejected <= reference[1] and misses <= reference[2], f'{key} added rejection or deadline miss')
                samples[side].append({**work, **resources})
        result = {}
        for metric in samples[0][0]:
            previous, current = ([r[metric] for r in side] for side in samples)
            a, b = median(previous), median(current)
            result[metric] = [float(a), float(b)]
            if '/' in metric:
                tolerance = 2 if metric.split('/')[1] in NOISE else 0
                if any(abs(v-a)*100 > a*tolerance for v in previous):
                    unstable.append([*case, metric])
                elif b*100 > a*(100+tolerance):
                    failures.append([*case, metric])
            elif ((metric == 'control_wait_us' and (b > a or (serial and b == a)))
                  or (metric in ('p95_us', 'p99_us') and b > a)
                  or (metric == 'palw_per_s' and b < a)):
                failures.append([*case, metric])
        report.append({'case': case, 'medians_baseline_candidate': result})
    return {'status': 'FAIL' if failures else 'HOLD' if unstable else 'PASS',
            'commits': [base['commit'], candidate['commit']], 'binary_sha256': [base['binary_sha256'], candidate['binary_sha256']],
            'failures': failures, 'unstable_baseline': unstable, 'comparisons': report}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--t12', choices=('width', 'delta'))
    parser.add_argument('baseline')
    parser.add_argument('candidate')
    args = parser.parse_args()
    try:
        result = evaluate(load(args.baseline), load(args.candidate), args.t12)
        if args.t12:
            result['comparison'] = 't12-' + args.t12
    except (KeyError, ValueError, TypeError, OSError, RecursionError) as exc:
        result = {'status': 'FAIL', 'invalid_evidence': str(exc)}
    print(json.dumps(result, ensure_ascii=False, allow_nan=False))
    return {'PASS': 0, 'FAIL': 1, 'HOLD': 2}[result['status']]


if __name__ == '__main__':
    raise SystemExit(main())
