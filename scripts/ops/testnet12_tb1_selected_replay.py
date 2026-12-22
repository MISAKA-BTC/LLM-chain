"""Offline Rust/Python comparison on one authenticatable RC3 header capture.

The origins are hypothetical. Matching a timing projection authorizes no
signing, admission, reservation, receipt or transition on the network.
"""
import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import subprocess

from testnet12_mad2_first_preflight import document
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_chain import SLOTS, SERVICE, BOUND, replay_origin
from testnet12_tb1_freeze_occupancy import analyze
from testnet12_tb1_ready_room import stage_rates

LAGS = [2, 1, 4, 2, 1, 4]
DOMAIN = ("pending", "timingOnly", "occupiedFreeze", "expired", "stageCapacity", "edgeLimit")


def queries(rows, origins, rates, busy):
    path = [" ".join(map(str, (r[0], r[4], r[1], r[2], int(i in busy)))) for i, r in enumerate(rows)]
    path.append("--")
    expected = []
    totals = Counter()
    for origin in origins:
        result = replay_origin(rows, rates, origin, busy, LAGS)
        totals["origins"] += 1
        totals["roleTiming"] += int(result["roleThrough"] == len(LAGS))
        totals["combinedTiming"] += int(result["roleThrough"] == len(LAGS) and result["allPaidTiming"])
        for stage in result["stages"]:
            if stage["role"] == "noInitialRoom":
                totals["noInitialRoom"] += 1
                continue
            anchor, start = stage["anchor"], stage["startDaa"]
            for name, begin, lo, hi in SLOTS:
                fields = (rows[anchor][0], anchor, begin, start+lo-2, start+lo, start+hi, BOUND, *rates[name])
                path.append(" ".join(map(str, fields)))
                status = stage[name]
                require(status in DOMAIN, "unexpected projection result")
                close = None
                if status == "timingOnly":
                    close = stage[name+"Close"]-anchor
                elif status == "occupiedFreeze":
                    # Pin the first eligible edge even if it was occupied.
                    point = next(i for i in range(anchor+begin+sum((48,16,16,16))+1, len(rows))
                                 if rows[i][2] >= start+lo-2)
                    require(point in busy and rows[point][2] < start+lo, "misplaced occupied cut")
                    close = point-anchor
                expected.append((status, close))
    return ("\n".join(path)+"\n").encode("ascii"), expected, totals


def check_results(expected, raw):
    results = Counter()
    require(expected, "no native queries")
    for i, ((status, close), line) in enumerate(zip(expected, raw.splitlines(), strict=True)):
        n, kind, edges = line.split()
        require(n == str(i) and kind == status[0].upper()+status[1:] and edges.isdecimal() and
                int(edges) <= BOUND and (close is None or int(edges) == close), f"clock mismatch at query {i}")
        results[status] += 1
    return results


def compare(binary, trace, profile):
    history = analyze(trace)
    rows = document(trace)["trace"]
    rates = {name: stage_rates(profile["phases"][name]) for name, *_ in SLOTS}
    origins = [i for i, row in enumerate(rows) if i and row[2]+len(LAGS)*SERVICE+12 <= rows[-1][2]]
    require(origins, "trace too short for six services")
    report = {}
    for mode, occupied in (("clocksOnly", set()), ("allNonCoinbase", {i for i, r in enumerate(rows) if r[5] > 1})):
        request, expected, counts = queries(rows, origins, rates, occupied)
        output = subprocess.check_output([str(binary.resolve(strict=True))], input=request, timeout=90)
        verified = check_results(expected, output.decode("ascii"))
        report[mode] = dict(outcomes=counts, lanes=verified, requestSha256=sha256(request).hexdigest(),
                            nativeSha256=sha256(output).hexdigest())
    return dict(traceSha256=history["traceSha256"], binarySha256=sha256(binary.read_bytes()).hexdigest(),
                service=SERVICE, roleExtraEdges=LAGS, rates=rates, scenarios=report, signed=False,
                signingAuthorized=False, accepted=False, scope="selected lane timing only")


if __name__ == "__main__":
    from testnet12_tb1_native_preview import inputs
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("trace", type=Path)
    args = parser.parse_args()
    print(json.dumps(compare(args.binary, args.trace.read_bytes(), inputs()[2]), sort_keys=True, indent=2))
