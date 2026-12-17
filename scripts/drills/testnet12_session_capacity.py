"""Read-only lower bounds for the isolated 106253615 two-job Mac rehearsal.

Recompute the peaks from the pinned, comparable eight-node runs. This report
does not authorize a launch or establish memory usage of live observers.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess

DATA = Path(__file__).resolve().parents[2] / 'docs/evidence/palw/devnet-seven-1216'
SOURCES = '6090a9ce7a127f55fa615e128c7e71eb783c1a41601d687415065726a8cc04c7'
BASELINE = '275f6e5cdc7831cec772ac7397dc1760254a14c7c516ff895f843b1a7c803d72'
PHYSICAL = 32 << 30
DISK_FLOOR = 24_719_239_750


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def count(value):
    check(type(value) is int and value >= 0, 'invalid counter')
    return value


def verified(path, expected):
    raw = path.read_bytes()
    check(hashlib.sha256(raw).hexdigest() == expected, f'changed {path.name}')
    return raw


def sample(start, rows, source):
    budget = start['carriedBudgets']
    check(budget['sourceCommit'] == source and budget['maximumFreshJobs'] == 2
          and budget['maximumElapsedSeconds'] == 7200 and budget['maximumSetupSeconds'] == 3000
          and start['physicalMemoryBytes'] == PHYSICAL and budget['publicActivity'] is False
          and start['originalRuntimeDeadlineUnixNs'] == budget['absoluteStopUnixNs'],
          'incompatible starting resources')
    last = count(start['observedUnixNs'])
    high = count(start['freeBytes'])
    drawdown = rss = complete = total = 0
    for row in rows:
        stamp = count(row['observedUnixNs'])
        check(stamp > last and row['clock']['genesis'] == budget['genesis']
              and row['originalRuntimeDeadlineUnixNs'] == budget['absoluteStopUnixNs'],
              'mixed or reordered stream')
        last = stamp
        usage = row['nativeNodeResidentBytes']
        check(isinstance(usage, dict) and len(usage) <= 8 and
              all(re.fullmatch('[1-9][0-9]*', pid) and count(v) > 0 for pid, v in usage.items())
              and sum(usage.values()) == count(row['nativeNodeAggregateResidentBytes']), 'bad process accounting')
        total += 1
        complete += len(usage) == 8
        rss = max(rss, row['nativeNodeAggregateResidentBytes'])
        free = count(row['freeBytes'])
        high = max(high, free)
        drawdown = max(drawdown, high - free)
    check(complete > 0, 'missing eight-node sample')
    return dict(source=source, samples=total, eightNodeSamples=complete, rssBytes=rss, drawdownBytes=drawdown)


def history(base):
    items = json.loads(verified(DATA/'capacity-sources-1216.json', SOURCES))
    check(len(items) == len({i['streamSha256'] for i in items}) == 10, 'incomplete comparison')
    result = []
    for item in items:
        directory = base / item['directory']
        start = json.loads(verified(directory/'starting-resources.json', item['startSha256']))
        stream = verified(directory/'resources-and-native-cuts.ndjson', item['streamSha256'])
        result.append(sample(start, map(json.loads, stream.splitlines()), item['source']))
    return result


def lower_bounds(samples, fixture, weight, disk, memory):
    # Preserve the prior per-process allowance, four mappings, four execution
    # slots and ten retained copies. Peak free-space loss includes DB growth.
    peak = max(count(fixture[k]) for k in ('peakRssBytes', 'peakFootprintBytes'))
    grain = 16 << 20
    lane = max(2 << 30, (peak + (256 << 20) + grain - 1) // grain * grain)
    rss = max(r['rssBytes'] for r in samples)
    loss = max(r['drawdownBytes'] for r in samples)
    working = rss + 4 * (lane + count(weight)) + (1 << 30)
    # The high-water projection is diagnostic. It must not block a new
    # session while the monitored volume remains above its live stop floor.
    projected = DISK_FLOOR + max(loss, 2_250_000_000) + 10 * max(400_000_000, count(fixture['archiveBytes'])) + (16 << 20)
    check(count(memory) <= PHYSICAL, 'invalid memory estimate')
    return dict(peakNodesBytes=rss, largestDrawdownBytes=loss, laneBytes=lane, lanes=4,
                requiredMemoryBytes=working, estimatedMemoryBytes=memory, memoryMarginBytes=memory-working,
                requiredDiskBytes=DISK_FLOOR, freeDiskBytes=count(disk), diskMarginBytes=disk-DISK_FLOOR,
                projectedDiskBytes=projected, projectedDiskDeficitBytes=max(0, projected-disk),
                belowMinimum=memory < working or disk <= DISK_FLOOR)


def observe(base, log):
    basis = json.loads(verified(DATA/'capacity-comparison-1216.json', BASELINE))
    fixture = basis['fixture']
    verified(log, fixture['logSha256'])
    summaries = history(base)
    size = subprocess.check_output(['/usr/sbin/sysctl', '-n', 'hw.memsize'], timeout=10)
    check(int(size) == PHYSICAL, 'different host size')
    pressure = subprocess.check_output(['/usr/bin/memory_pressure', '-Q'], text=True, timeout=10)
    match = re.search(r'System-wide memory free percentage: (\d+)%', pressure)
    check(match is not None, 'memory estimate unavailable')
    limits = lower_bounds(summaries, fixture, basis['estimate']['perLaneWeightsBytes'],
                          shutil.disk_usage(base).free, PHYSICAL * int(match[1]) // 100)
    return dict(observedUtc=datetime.now(timezone.utc).isoformat(), candidate=fixture['source'],
                sourceListSha256=SOURCES, fixtureBasisSha256=BASELINE, histories=summaries,
                bounds=limits, observerMemoryVerified=False, launchAuthorized=False)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('base', type=Path)
    parser.add_argument('log', type=Path)
    args = parser.parse_args()
    report = observe(args.base, args.log)
    print(json.dumps(report, indent=2))
    raise SystemExit(2 if report['bounds']['belowMinimum'] else 0)
