"""Read-only per-node diagnostic samples. Use one run, profile and node per report.

Enable kaspad::palw_tb1_holder::successor_timing=debug for local poll timers.
During a run: python3 scripts/ops/palw_holder_metrics.py collect --port 26314 --samples 120 > resources.jsonl
Afterwards: python3 scripts/ops/palw_holder_metrics.py report node.log cli.stderr resources.jsonl

All intervals are local. A schedule read includes cached reads, decoding and
callback work. Process I/O covers the node, not just RocksDB. Queue time ends
at first successful disposition check. Submission ends at first observed
selected identical statement, including retries and observation delay.
Authority starts at observed absence of signed resident authority. Ready and dispatch waits are
reported separately. Censored durations are lower bounds for incomplete
waits and never included in completed percentiles. Unobserved waits have
no duration. No inference of protocol deadlines or Final.
"""
import argparse
from collections import Counter, defaultdict
import json
import math
from pathlib import Path
import re
import sys
import time

SAMPLES = {
    'poll_thread_cpu_ns', 'authority_missing', 'authority_wait_us', 'gc2_queued_routes',
    'gc2_schedule_read_us', 'minimal_material_read_us', 'minimal_material_bytes',
    'minimal_queue_us', 'minimal_submit_attempt', 'minimal_submit_to_selected_us',
    'minimal_queue_to_ready_us', 'minimal_queue_to_submit_us', 'minimal_waiting_scan_count',
    'minimal_complete_without_submit_count', 'minimal_obsolete_count', 'minimal_epoch_changed_count',
    'minimal_shutdown_count', 'minimal_queue_censored_us', 'minimal_queue_to_ready_censored_us',
    'minimal_queue_to_submit_censored_us', 'minimal_submit_to_selected_censored_us',
    'minimal_invalid_scan_count', 'minimal_scan_error_count', 'holder_submit_observation_missed_count',
    'court_credit_read_us',
}
RESOURCES = {
    'processMetrics': ('cpuUsage', 'residentSetSize', 'fdNum', 'diskIoReadPerSec', 'diskIoWritePerSec'),
    'consensusMetrics': ('nodeDatabaseBlocksCount', 'nodeDatabaseHeadersCount', 'networkMempoolSize'),
    'storageMetrics': ('storageSizeBytes',),
}
RESOURCE_EVENT = 'palw-node-resources-v1'
TCP = 'paid-archive-tcp-attempt-v1'
POLL = 'tb1-successor-poll-v1 '
HOLDER = 'palw-holder-sample-v1 '
STAGE = r'\("([a-z0-9-]+)", ([0-9]+)\)'
EXPECTED = SAMPLES | {k for fields in RESOURCES.values() for k in fields} | {
    'poll_us', 'start_gap_us', 'vss_ms', 'stage.selected-view_us', 'stage.court-confirmed-relay_us',
    'stage.gc2-poll_us', 'stage.resident-cycle_us', 'archive.completed_us',
    'archive.failed_us', 'archive.read_bytes', 'archive.written_bytes', 'metrics_rpc_us',
}


def number(x):
    if type(x) not in (int, float) or not 0 <= x < math.inf:
        raise ValueError('invalid measurement')
    return x


def resource_row(rpc):
    start = time.monotonic_ns()
    result = rpc.call('getMetrics', dict(processMetrics=True, connectionMetrics=False, bandwidthMetrics=False,
                                         consensusMetrics=True, storageMetrics=True, customMetrics=False))
    end = time.monotonic_ns()
    values = {'metrics_rpc_us': (end - start) // 1000}
    for group, names in RESOURCES.items():
        fields = result.get(group) or {}
        # Zero-initialized process snapshot precedes the monitor's first tick.
        if group == 'processMetrics' and not number(fields.get('coreNum', 0)):
            continue
        for name in names:
            value = fields.get(name)
            if value is not None and not (name == 'storageSizeBytes' and value == 0):
                values[name] = number(value)
    return dict(event=RESOURCE_EVENT, observedMonotonicNs=end, utcNs=time.time_ns(), values=values)


def observe(line, data, events):
    if HOLDER in line:
        match = re.fullmatch(r'metric=([a-z0-9_]+) value=([0-9]+)', line.split(HOLDER, 1)[1])
        if not match or match[1] not in SAMPLES:
            raise ValueError('invalid holder sample')
        data[match[1]].append(int(match[2]))
    elif POLL in line:
        match = re.search(r' start_gap_us=(?:None|Some\(([0-9]+)\)) total_us=([0-9]+) ok=(true|false) stages_us=\[(.*)\]$', line)
        if not match or not re.fullmatch(STAGE + '(?:, ' + STAGE + ')*', match[4]):
            raise ValueError('invalid poll sample')
        events['poll_ok' if match[3] == 'true' else 'poll_failed'] += 1
        if match[1] is not None:
            data['start_gap_us'].append(int(match[1]))
        data['poll_us'].append(int(match[2]))
        for stage, value in re.findall(STAGE, match[4]):
            data['stage.' + stage + '_us'].append(int(value))
    elif '[palw-tb1-holder] VSS exchange complete ' in line:
        match = re.search(r' elapsed_ms=([0-9]+) .* sample_usable=(true|false) ', line)
        if not match:
            raise ValueError('invalid VSS sample')
        if match[2] == 'true':
            data['vss_ms'].append(int(match[1]))
        else:
            events['vss_excluded'] += 1
    elif TCP in line or RESOURCE_EVENT in line:
        row = json.loads(line)
        if row.get('event') == RESOURCE_EVENT:
            fields = row['values']
            if not fields.keys() <= ({k for names in RESOURCES.values() for k in names} | {'metrics_rpc_us'}):
                raise ValueError('invalid resource fields')
            for key, value in fields.items():
                if key != 'storageSizeBytes' or value != 0:
                    data[key].append(number(value))
        elif row.get('event') == TCP:
            if type(row['completed']) is not bool:
                raise ValueError('invalid transfer outcome')
            data['archive.completed_us' if row['completed'] else 'archive.failed_us'].append(number(row['elapsedMicros']))
            data['archive.read_bytes'].append(number(row['tcpStreamReadBytes']))
            data['archive.written_bytes'].append(number(row['tcpStreamWrittenBytes']))


def describe(values):
    values.sort()
    n = len(values)
    return dict(count=n, p50=values[(n-1)//2] if n else None, p95=values[(95*n-1)//100] if n else None,
                p99=values[(99*n-1)//100] if n else None, maximum=values[-1] if n else None)


def report(lines):
    data, events = defaultdict(list), Counter()
    for i, line in enumerate(lines, 1):
        try:
            observe(line.strip(), data, events)
        except (KeyError, TypeError, ValueError, AttributeError) as error:
            raise ValueError(f'invalid diagnostic record at input line {i}') from error
    return dict(scope='local observation only', percentile='nearest rank', events=dict(events),
                metrics={key: describe(data[key]) for key in sorted(EXPECTED | data.keys())})


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True, dest='mode')
    collect = commands.add_parser('collect')
    collect.add_argument('--samples', required=True, type=int)
    collect.add_argument('--port', type=int, default=26314)
    collect.add_argument('--interval', type=float, default=1.0)
    commands.add_parser('report').add_argument('logs', type=Path, nargs='+')
    args = parser.parse_args()
    if args.mode == 'report':
        def lines():
            for path in args.logs:
                with path.open(encoding='utf-8') as source:
                    yield from source
        print(json.dumps(report(lines()), indent=2, allow_nan=False))
        return
    if args.samples < 1 or not 0 < args.interval < math.inf:
        parser.error('positive sample count and interval required')
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'drills'))
    from misaka_wrpc_json import WsRpc
    rpc = WsRpc(port=args.port)
    try:
        for index in range(args.samples):
            if index:
                time.sleep(args.interval)
            print(json.dumps(resource_row(rpc), allow_nan=False), flush=True)
    finally:
        rpc.close()


if __name__ == '__main__':
    main()
