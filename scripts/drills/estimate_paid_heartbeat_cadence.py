"""Offline estimate for a paid isolated genesis with the attempt-priority grace active.

Use the pinned checkout and saved node-1/node.log and paid-clock-rate.json.
For genesis 35932d9e the observed EXEC headers spanned 340 DAA steps.
Pass --first-daa 1478 --last-daa 1817 --observed-rate 99.0505906867
--compare-step-ms 47500 --service-scale 0.8 to reproduce that comparison.
The scale applies to the entire sampled local processing duration. A projected
gain requires a separate measurement on the final binary and ordinary workers.
"""
import argparse
from datetime import datetime
import hashlib
import json
import math
from pathlib import Path
import re
import statistics


def native_interval(root):
    def integer(file, name):
        text = (root / 'consensus/core/src' / file).read_text()
        match = re.search(rf'^pub const {name}: u64 = ([0-9_]+);$', text, re.MULTILINE)
        if not match:
            raise ValueError(f'cannot resolve native constant {name}')
        return int(match[1])

    return (integer('palw_heartbeat_v1.rs', 'HEARTBEAT_RECOVERY_INTERVAL_MS'),
            integer('palw_real_share_v1.rs', 'PALW_REAL_TICK_GRACE_MS_V1'))


def merge_samples(lines, first_daa, last_daa):
    pattern = re.compile(r'^(\S+ \S+) .*?heartbeat #(\d+) [0-9a-f]{128} — '
                         r'(granted|holds the open slot, not granted yet):.* DAA (\d+)$')
    samples = []
    previous = None
    for line in lines:
        row = pattern.match(line)
        if not row:
            continue
        daa = int(row[4])
        serial = int(row[2])
        at = datetime.fromisoformat(row[1])
        if at.utcoffset() is None:
            raise ValueError('heartbeat log has no UTC offset')
        holds = row[3].startswith('holds')
        if previous is not None and first_daa <= daa <= last_daa and not holds:
            prior_daa, prior_serial, prior_at, prior_holds = previous
            if (daa, serial, True) == (prior_daa, prior_serial + 1, prior_holds) and at > prior_at:
                samples.append((at - prior_at).total_seconds())
        previous = daa, serial, at, holds
    if len(samples) < 2:
        raise ValueError('need at least two adjacent hold/merge pairs in the observed DAA window')
    return samples


def estimate(samples, slots, step_ms, rate, recovery_ms, grace_ms, scale):
    if min(slots, step_ms, recovery_ms, grace_ms) <= 0 or not (0 < rate <= 100 and 0 < scale <= 1):
        raise ValueError('invalid isolated historical clock or processing assumption')
    if len(samples) < 2 or any(not math.isfinite(v) or v <= 0 for v in samples):
        raise ValueError('invalid merge durations')
    # A grant timestamp can be slightly after its command. At an exact multiple
    # use the following command, conservatively retaining this positive phase.
    commands = (recovery_ms + grace_ms) // step_ms + 1
    period = step_ms / (1000 * rate)
    intervals = []
    for shift in range(0, len(samples), 7):
        ready = 0.0
        for i in range(slots + 1):
            held = ready + scale * samples[(shift + 2*i) % len(samples)]
            merged = held + scale * samples[(shift + 2*i + 1) % len(samples)]
            if i == 0:
                first = merged
            ready = max(merged, (math.floor(held / period) + commands) * period)
        intervals.append(merged - first)
    return dict(stepMs=step_ms, commandPeriodsPerSlot=commands, assumedServiceTimeScale=scale,
                medianSeconds=statistics.median(intervals), minimumSeconds=min(intervals), maximumSeconds=max(intervals))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--source-root', type=Path, default=Path(__file__).resolve().parents[2])
    p.add_argument('--node-log', type=Path, required=True)
    p.add_argument('--first-daa', type=int, required=True)
    p.add_argument('--last-daa', type=int, required=True)
    p.add_argument('--clock-evidence', type=Path, required=True, help='paid-clock-rate.json of the reviewed run')
    p.add_argument('--observed-rate', type=float, required=True, help='header milliseconds per measured wall millisecond')
    p.add_argument('--compare-step-ms', type=int, action='append', default=[])
    p.add_argument('--service-scale', type=float, action='append', default=[])
    args = p.parse_args()
    recovery, grace = native_interval(args.source_root)
    settings = json.loads(args.clock_evidence.read_bytes())
    # The reviewed driver records its fixed STEP_MS in maximumStepMs.
    current = settings['maximumStepMs']
    steps = list(dict.fromkeys([current, *args.compare_step_ms]))
    if any(step <= 0 or step > current for step in steps):
        p.error('step exceeds the fixed run limit')
    data = args.node_log.read_bytes()
    samples = merge_samples(data.decode().splitlines(), args.first_daa, args.last_daa)
    slots = args.last_daa - args.first_daa + 1
    estimates = [estimate(samples, slots, step, args.observed_rate, recovery, grace, scale)
                 for step in steps for scale in dict.fromkeys([1.0, *args.service_scale])]
    print(json.dumps(dict(scope='isolated heartbeat cadence estimate with active attempt priority',
                          nodeLogSha256=hashlib.sha256(data).hexdigest(), recoveryMs=recovery, attemptGraceMs=grace,
                          measuredRate=args.observed_rate, firstDaa=args.first_daa, lastDaa=args.last_daa,
                          slots=slots, observedMergeSamples=len(samples), currentStepMs=current, maximumStepMs=current,
                          serviceModel='Rotate observed merge times for both operations; wall interval includes their local processing.',
                          estimates=estimates, actualInferenceIntervalMeasured=False), indent=2))


if __name__ == '__main__':
    main()
