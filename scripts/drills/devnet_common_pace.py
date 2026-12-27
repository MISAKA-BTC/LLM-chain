"""Time selected transitions using synchronous loopback RPC sweeps, not header clocks.

This measures when all eight endpoints were observed at the same tip. It
cannot establish production timestamps, market latency or public throughput.
"""
import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path

from protected_claim_observation import require


def measure(rows, path):
    """Use only adjacent, unanimous sweeps. Count actual links, including empty steps."""
    index = {v["sink"]: i for i, v in enumerate(path)}
    require(len(index) == len(path) and len(path) >= 2, "ambiguous selected path")
    for parent, child in zip(path, path[1:]):
        require(child["parent"] == parent["sink"] and child["parents"] == [parent["sink"]]
                and child["blue"] > parent["blue"] and child["daa"] >= parent["daa"]
                and type(child["algo"]) is int, "unlinked selection")
    excluded, algorithms = Counter(), Counter()
    count = intervals = elapsed = still = longest = flat = daa = max_span = 0
    prev_end = previous = furthest = None
    for row in rows:
        count += 1
        require(len(row) == 8, "incomplete sweep")
        for start, stop, tip, single in row:
            require(type(start) is type(stop) is int and 0 <= start <= stop
                    and type(tip) is str and type(single) is bool, "bad sweep")
        start = min(x[0] for x in row)
        end = max(x[1] for x in row)
        require(prev_end is None or start > prev_end, "overlap or clock regression")
        max_span = max(max_span, end-start)
        tips = {x[2] for x in row}
        if len(tips) != 1 or not all(x[3] for x in row):
            excluded["unconfirmed"] += 1
            previous = None
        elif row[0][2] not in index:
            excluded["outside_path"] += 1
            previous = None
        elif end-start > 250_000_000:
            excluded["slow_sweep"] += 1
            previous = None
        else:
            current = index[row[0][2]]
            require(furthest is None or current >= furthest, "selected path reversal")
            furthest = current
            if previous is not None:
                gap = end-prev_end
                if gap > 750_000_000:
                    excluded["sampling_gap"] += 1
                    flat = 0
                else:
                    intervals += 1
                    elapsed += gap
                    if current == previous:
                        still += 1
                        flat += gap
                        longest = max(longest, flat)
                    else:
                        flat = 0
                        algorithms.update(x["algo"] for x in path[previous+1:current+1])
                        daa += path[current]["daa"] - path[previous]["daa"]
            else:
                flat = 0
            previous = current
        prev_end = end
    require(elapsed > 0, "no continuous unanimous interval")
    steps = sum(algorithms.values())
    return dict(sweeps=count, excluded=dict(excluded), intervals=intervals, maxSweepNs=max_span,
                coveredSeconds=elapsed/1e9, stationaryIntervals=still, longestObservedStationarySeconds=longest/1e9,
                selectedLinks=steps, algorithms=dict(algorithms), daaAdvance=daa, selectedLinksPerSecond=steps*1e9/elapsed,
                publicMeasurement=False, privateClock=True, marketLatency="not_checked", execTarget="not_checked")


def report(root, samples, blue):
    from testnet12_tb1_carriage_audit import selected_drive, unique

    start, _, active, points, pins, _ = selected_drive(root, blue)
    raw = samples.read_bytes()
    require(raw.endswith(b"\n"), "incomplete sample")
    rows = (json.loads(s, object_pairs_hook=unique) for s in raw.splitlines())
    meta = next(rows)
    require(meta["genesis"] == start["genesis"] and meta["peers"] == active["peers"]
            and meta["pids"] == active["pids"] and all(type(n) is int and n > 0 for n in meta["pids"]),
            "different fleet")
    return dict(measure(rows, [points[k] for k in sorted(points)]), genesis=meta["genesis"],
                sampleSha256=sha256(raw).hexdigest(), through=points[blue]["sink"], inputs=pins)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("samples", type=Path)
    parser.add_argument("--through-blue", type=int, required=True)
    args = parser.parse_args()
    print(json.dumps(report(args.root, args.samples, args.through_blue), sort_keys=True))
