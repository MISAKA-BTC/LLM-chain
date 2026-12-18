"""Attribute the first skipped preparation point only at timing-compatible paid closes.

Use four peers' selected headers and their overlap with previously verified
three-peer bodies. Replay one immediate deferral only, never change the plan.
"""
from bisect import bisect_left
from collections import Counter
from hashlib import sha256
from pathlib import Path
import json
import sys

from testnet12_tb1_cut_bodies import ClockReplay, E, collect, digest, edges, read, require, verify_bodies
from testnet12_tb1_history import paid_closes, paired_after_cut


def first_gap(rows, merges, clocks, origin, cuts, result):
    """Return the closing edge's index for coverage evidence, never a new header."""
    scores = [row[1] for row in rows]
    require(len(rows) >= len(merges) + 1 and origin in scores and cuts
            and all(a < b for a, b in zip(scores, scores[1:]))
            and min(cuts) > 0 and origin + max(cuts) <= scores[-1], "unobserved preparation range")
    for offset in sorted(cuts):
        target = origin + offset
        end = bisect_left(scores, target)
        if scores[end] == target:
            continue
        j = end - 1
        if j >= len(merges):
            result["outsideBodyCoverage"] += 1
            return None
        extra, eligible, _ = merges[j]
        require(scores[end]-scores[j] == extra + 1, "mismatched merge size")
        if not eligible:
            result["ineligible"] += 1
        elif target != scores[j] + 1:
            result["needsMultipleSteps"] += 1
        elif end == len(merges):
            result["missingRejoinEdge"] += 1
        else:
            # Single-step narrowing, then immediately restore all carried
            # Blues. Check the remainder of the captured body suffix too.
            clocks.check(result, scores.index(origin), {j: extra}, None)
        return end
    result["alreadyExact"] += 1
    return None


def review(history, root, profile):
    prior = read(E/"tb1-template-cuts-311.json")
    cut = read(E/"ordinary-deployed-31560.json")
    capture = read(history/"shared-four.json")
    point = capture["observation"]["point"]
    require(point == read(E/"template-pruning-315.json")["paid135M"]["observation"]["point"],
            "unrelated producer capture")
    peers = [read(history/f"four-time{i}.json.gz") for i in range(4)]
    source = read(root/"ready/repeat1797558353753395000.json")
    shared = source["native"]["sharedSeats"]
    binary = root/"verify"
    require(sha256(binary.read_bytes()).hexdigest() == prior["nativeSha256"]
            and source["auditSha256"] == prior["nativePreviewSha256"]
            and source["profileSha256"] == prior["profileSha256"] == sha256(profile.read_bytes()).hexdigest(),
            "unrelated native checks")
    plans = {k: shared[k+"Preview"] for k in ("paid", "doubleBlue", "compact", "sampled", "ready")}
    for name in ("sampled", "ready"):
        require(plans[name]["relativeRounds"] == prior[name], "changed schedule")
    outcome = paired_after_cut(peers, point, cut, plans)
    rows = peers[0]["data"][::-1][outcome["excludedEarlier"]:]
    full = read(history/"timing-four.json")
    require(len(peers[0]["data"]) == 961 and digest(peers[0]["data"]) == full["traceSha256"], "different replay")
    stop = read(E/"linux-start-286.json")["after3"]
    endpoint = read(E/"remote-restart-310.json")["observations"][-1]["point"]
    prefix, blocks, bodies = collect(root, endpoint, cut["afterBlock"], stop["block"])
    require(rows[:len(prefix)] == prefix and digest(prefix) == prior["traceSha256"], "divergent body interval")
    checked = verify_bodies(binary, bodies)
    require(digest(checked) == prior["checkedSha256"], "different verified bodies")
    merges, clocks = edges(prefix, blocks, checked), ClockReplay(prefix, blocks, checked)
    checks = {}
    for name in ("sampled", "ready"):
        trial = outcome["trials"][name]
        plan = plans[name]
        origins = paid_closes(plan, rows[::-1], trial["origins"], locate=True)["finalOrigins"]
        cuts = [n for purpose in ("EXEC", "PANEL") for n in plan["relativeRounds"][purpose]["vssAndFreezeBlue"][:5]]
        result = Counter()
        witnesses = []
        for origin in origins:
            end = first_gap(rows, merges, clocks, origin, cuts, result)
            if end is not None:
                witnesses.append([origin, prefix[end][0]])
        checks[name] = dict(firstGaps=result, distinctEdges=len({h for _, h in witnesses}), witnessSha256=digest(witnesses))
    replay = clocks.run(binary, profile, {}, 0)
    for name, row in checks.items():
        require(sum(row["firstGaps"].values()) == outcome["trials"][name]["earliestFinal"], "unaccounted first gap")
    return dict(outcome, checks=checks, headerPeers=4, fullTraceSha256=full["traceSha256"],
                bodyPeers=3, bodyEndDaa=prefix[-1][2], checkedSha256=digest(checked), clock=replay,
                immediateRejoinOnly=True, fullRecoveryVerified=False)


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), indent=2))
