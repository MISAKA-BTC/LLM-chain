"""Count the Blue contribution needed from side attempts at paid closes.

This only bounds the composition of fixed histories. Removing a side block
could change the DAG and the clock. Never pass a projection to a signer.
"""
from bisect import bisect_left
from itertools import pairwise
import json
from pathlib import Path
import sys

from testnet12_blue_merges import E, digest, read, require
from testnet12_public_fence_preflight import uint


def contribution(trace, proof):
    """Each selected edge adds one. Only extra Blues affect the remainder."""
    require(len(trace) > 1 and trace[-1][2] > trace[0][2]
            and all(uint(r[1]) and uint(r[2]) for r in trace)
            and all(p[1] < q[1] and p[2] <= q[2] <= p[2]+1 for p, q in pairwise(trace)), "incomplete interval")
    delta = trace[-1][1] - trace[0][1]
    edges = len(trace) - 1
    fields = ("blue.FALLBACK", "blue.REAL", "blue.LEGACY_HEARTBEAT")
    require(all(uint(v) for v in proof.values()) and not any(k.startswith("blue.") and k not in fields for k in proof),
            "unknown Blue class")
    base, real, beats = (proof.get(k, 0) for k in fields)
    require(proof["blueDelta"] == delta == edges + base + real + beats and proof["edges"] == edges,
            "different selected or Blue totals")
    return dict(firstDaa=trace[0][2], lastDaa=trace[-1][2], daa=trace[-1][2]-trace[0][2], selected=edges,
                blue=delta, base=base, real=real, sideHeartbeat=beats)


def required_attempts(trace, extra_beats, plan, width):
    """Necessary counts at a close, starting without a deferred backlog.

    Take the largest edge count before release, plus ALL observed extra
    heartbeats, even those outside this window. At least the remaining
    Blue must be side attempts. For the upper bound, count only the
    selected edges already required at the first allowed DAA.
    """
    ex, pa = (plan[key]["releaseFromDaa"] for key in ("EXEC", "PANEL"))
    require(all(uint(x) for x in (ex, pa, width, extra_beats)) and 0 < pa-width < ex < pa,
            "invalid time bounds")
    scores = [row[2] for row in trace]
    require(all(uint(n) for n in scores) and all(x <= y <= x+1 for x, y in pairwise(scores)), "missing score")
    anchors = [i for i, d in enumerate(scores) if scores[-1] >= d+pa]
    require(anchors, "no complete window")
    results = {}
    for purpose, start, end in (("EXEC", pa-width, ex), ("PANEL", ex, pa)):
        cut = plan[purpose]["vssAndFreezeBlue"][5]
        require(uint(cut) and cut > 0, "invalid close")
        earliest = min(bisect_left(scores, scores[i]+start)-i for i in anchors)
        latest = max(bisect_left(scores, scores[i]+end)-1-i for i in anchors)
        require(0 < earliest <= latest, "invalid edge range")
        results[purpose] = dict(cut=cut, selectedEdges=[earliest, latest],
                                necessarySideAttempts=[max(0, cut-latest-extra_beats), cut-earliest] if cut >= earliest else None)
    return dict(completeOrigins=len(anchors), **results)


def review(old_path, current_path):
    old, current = read(old_path), read(current_path)
    before = read(E/"tb1-rejoin-312.json")
    after = read(E/"tb1-template-cuts-311.json")
    require(digest(old) == before["traceSha256"] and digest(current) == after["traceSha256"] == before["recent"]["traceSha256"]
            and old[-1][2] < current[0][2], "wrong history")
    parts = {}
    for trace, point, evidence, labels in (
        (old, read(E/"preflight-30997.json")["checkpoint"], before, ("prior", "from30997")),
        (current, read(E/"linux-start-286.json")["after3"], after, ("earlier", "fromStopObservation")),
    ):
        mid, = [i for i, row in enumerate(trace) if row[:3] == [point["block"], point["blue"], point["daa"]]]
        for label, section in zip(labels, (trace[:mid+1], trace[mid:]), strict=True):
            parts[label] = contribution(section, evidence["proof"]["segments"][label])
    recent = [parts[k] for k in ("earlier", "fromStopObservation")]
    require(sum(x["real"] for x in recent) == 0, "non-BASE attempts in this interval")
    matched = [r["verified"] for r in before["recent"]["logs"] if r["observer"] in (0, 1)]
    require(len(matched) == 2 and matched[0]["mergeDigest"] == matched[1]["mergeDigest"]
            and all(r["confirmed"] == r["expected"] and r["confirmed"]["blue"] == sum(x["base"] for x in recent)
                    for r in matched), "missing work refusal evidence")
    plans = {"ready": after["ready"], "compact": read(E/"tb1-rolling-308.json")["relativeRounds"]}
    trials = {name: required_attempts(current, sum(x["sideHeartbeat"] for x in recent), plan, before["selectionEnvelope"]["finalDaa"])
              for name, plan in plans.items()}
    return dict(segments=parts, bounds=trials, oldTrace=digest(old), trace=digest(current), fixedDaaAndSelectedOrder=True,
                verifiedDeniedBlue=sum(x["base"] for x in recent), predictsFuture=False, actualPlan=False)


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), indent=2))
