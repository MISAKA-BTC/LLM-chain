"""Describe already filtered process snapshots from one isolated setup.

Same PID and executable at both ends is a sampling proxy, not a process
lifetime. A process may start and exit inside a gap, or reuse both fields.
No signature, transaction, network outcome or test verdict is inferred.
"""
from collections import Counter
import math


def _check(ok, message):
    if not ok:
        raise ValueError(message)


def _number(x):
    return type(x) in (float, int) and math.isfinite(x)


def summarize(rows, *, gap_limit, start=None, stop=None):
    _check(_number(gap_limit) and gap_limit > 0, 'invalid sampling gap')
    _check(all(t is None or _number(t) for t in (start, stop)), 'invalid window')
    _check(start is None or stop is None or start < stop, 'empty window')
    prev_time = None
    prev = set()
    elapsed = missing = 0.0
    seen, process, wall, peak = Counter(), Counter(), Counter(), Counter()
    for row in rows:
        now = row['at']
        _check(_number(now) and (prev_time is None or now > prev_time), 'invalid sample time')
        current = set()
        pids = set()
        for entry in row['processes']:
            pid, name = entry['pid'], entry['name']
            _check(type(pid) is int and pid > 0 and pid not in pids, 'invalid or repeated PID')
            _check(type(name) is str and name.strip(), 'missing executable')
            pids.add(pid)
            current.add((pid, name))
        if (start is None or start <= now) and (stop is None or now < stop):
            seen.update(name for pid, name in current - prev)
            for name, count in Counter(name for pid, name in current).items():
                peak[name] = max(peak[name], count)
        if prev_time is not None:
            left = prev_time if start is None else max(start, prev_time)
            right = now if stop is None else min(stop, now)
            duration = max(0, right - left)
            if now - prev_time > gap_limit:
                missing += duration
            elif duration:
                elapsed += duration
                for name, count in Counter(name for pid, name in current & prev).items():
                    wall[name] += duration
                    process[name] += count * duration
        prev_time, prev = now, current
    return dict(coveredSeconds=elapsed, excludedGapSeconds=missing, executables={
        name: dict(newSightings=seen[name], peakSampled=peak[name],
                   matchedWallSeconds=wall[name], matchedProcessSeconds=process[name])
        for name in sorted(peak.keys() | wall.keys())})
