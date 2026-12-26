"""Necessary Blue ranges for the paid TB1 close pair, not a signing tool.

Keep the observed DAA sequence, side colors and order. This never chooses
a plan, widens an authorization or asserts that an observed point will recur.
"""
from bisect import bisect_left
from itertools import pairwise
import json
from pathlib import Path
import sys

from testnet12_blue_merges import E, digest, read, require
from testnet12_public_fence_preflight import uint


def pending_bound(max_jump, cuts):
    """Bound lag at a signed cut under the carry rule in project().

    With no backlog, the first skipped position is at most J-1 steps away.
    The narrowed child advances by one each time and accumulates at most
    J-1 deferred Blues per step. If the next distinct cut is more than
    (J-1)^2 + J away, the entire backlog must merge before another cut
    can be skipped. This is a property of the fixed-color approximation.
    """
    require(uint(max_jump) and max_jump > 0 and len(cuts) >= 2
            and all(uint(c) and c > 0 for c in cuts), "invalid bound inputs")
    lag = (max_jump - 1) ** 2
    require(min(b-a for a, b in pairwise(cuts)) > lag + max_jump, "cannot separate adjacent deferrals")
    return lag


def close_ranges(trace, plan, final_width, *, origin_count=None):
    """Only consider origins with coverage up to PANEL release.

    EXEC closes strictly before its release. Even instantaneous processing
    cannot reach Final before PANEL release. PANEL closes after EXEC
    publication and Original, and strictly before its own release.
    """
    require(len(trace) > 1 and all(uint(row[1]) and uint(row[2]) for row in trace)
            and all(a[1] < b[1] and a[2] <= b[2] <= a[2] + 1 for a, b in pairwise(trace)), "invalid order")
    steps = max(b[1] - a[1] for a, b in pairwise(trace))
    for row in plan.values():
        timeline = row["vssAndFreezeBlue"]
        require(len(timeline) == 6 and all(uint(c) for c in timeline)
                and all(a < b for a, b in pairwise(timeline)), "invalid phase order")
    cuts = sorted({c for row in plan.values() for c in row["vssAndFreezeBlue"]})
    lag = pending_bound(steps, cuts)
    ex, panel = (plan[name]["releaseFromDaa"] for name in ("EXEC", "PANEL"))
    require(uint(ex) and uint(panel) and uint(final_width) and 0 < panel-final_width < ex < panel,
            "invalid or infeasible paid deadlines")
    scores = [row[2] for row in trace]
    windows = []
    if origin_count is not None:
        require(uint(origin_count) and 0 < origin_count <= len(trace), "invalid origin count")
    for _, origin_blue, daa, _ in trace[:origin_count]:
        if daa + panel > scores[-1]:
            break
        lo, mid, hi = (bisect_left(scores, daa + n) for n in (panel-final_width, ex, panel))
        if not lo < mid < hi:
            continue
        windows.append([(max(1, trace[l][1] - origin_blue - lag), trace[h-1][1] - origin_blue)
                        for l, h in ((lo, mid), (mid, hi))])
    require(windows, "no complete paired observation")
    pair = [plan[p]["vssAndFreezeBlue"][5] for p in ("EXEC", "PANEL")]
    return dict(firstDaa=scores[0], lastDaa=scores[-1], complete=len(windows), maxJump=steps,
                maxPending=lag, observedRanges={p: [min(r[i][0] for r in windows), max(r[i][1] for r in windows)]
                                                for i, p in enumerate(("EXEC", "PANEL"))},
                closePair=pair, insideBoth=sum(all(l <= cut <= h for (l, h), cut in zip(row, pair, strict=True))
                                                for row in windows))


def compare(before, after, pin):
    old, fit = read(before), read(after)
    baseline = read(E/"tb1-template-cuts-311.json")
    prior = read(pin)
    require(digest(old) == prior["traceSha256"] == "6832668d47af3db194516db13d146b429c88e31367f18e0421fc3e9fbf4a4dbc"
            and digest(fit) == baseline["traceSha256"]
            and old[-1][2] < fit[0][2] and not {r[0] for r in old}.intersection(r[0] for r in fit),
            "unverified or intersecting histories")
    width = read(E/"tb1-paid-clock-304.json")["results"]["paidPreview"]["nativeLimits"]["finalDaa"]
    require(prior["sampled"] == baseline["sampled"] and prior["ready"] == baseline["ready"], "retuned calendar")
    result = {}
    for name in ("sampled", "ready"):
        trial = baseline[name]
        a, b = (close_ranges(trace, trial, width) for trace in (old, fit))
        overlap = {}
        for purpose in ("EXEC", "PANEL"):
            x, y = (r["observedRanges"][purpose] for r in (a, b))
            lo, hi = max(x[0], y[0]), min(x[1], y[1])
            overlap[purpose] = [lo, hi] if lo <= hi else None
        result[name] = dict(prior=a, fitted=b, commonNecessaryRange=overlap)
    return dict(finalDaa=width, trials=result, fixedDaaAndColors=True, boundsOnly=True, actualPlan=False)


if __name__ == "__main__":
    print(json.dumps(compare(*map(Path, sys.argv[1:])), indent=2))
