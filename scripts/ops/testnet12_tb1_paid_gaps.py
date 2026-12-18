"""Compare TB1 paired preparation and close windows after the deployed checkpoint.

Match four peers' selected headers to three peers' verified bodies. Separate
the first skipped point with immediate rejoin from the multi-step projection.
Neither changes any signed schedule or supplies input to a signer.
"""
from bisect import bisect_left
from collections import Counter
from hashlib import sha256
from pathlib import Path
import json
import sys

from testnet12_tb1_cut_bodies import ClockReplay, E, collect, digest, edges, load_section, project, read, require, verify_bodies
from testnet12_tb1_ready_room import LOADS, stage_rates
from testnet12_tb1_history import distribution, paid_closes, paired_after_cut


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


def extend(root, suffix, rows, blocks, bodies):
    require(len(rows) > 1, "missing suffix")
    for i in ("0", "1", "3"):
        folder = suffix/i
        identity = read(root/i/"update/verified.json")
        require(read(folder/"trace.json") == rows, "different suffix headers")
        extra, raw = load_section(folder/"suffix", identity, rows)
        if i == "0":
            reference = (extra, raw)
        else:
            require(reference == (extra, raw), "different suffix bodies")
    for key in blocks.keys() & extra.keys():
        require(blocks[key] == extra[key] and bodies[key] == raw[key], "changed body across boundary")
    return blocks | extra, bodies | raw


def capacity_limits(samples):
    """Optimistic pooled bounds within each purpose, never transfer real reservations."""
    names = ("complaint", "correction", "consistency", "ready")
    require(samples and all(set(row) == {"EXEC", "PANEL"} and
                            all(len(values) == 4 and all(type(n) is int and n > 0 for n in values)
                                for values in row.values()) for row in samples), "invalid stage capacity")
    totals = [min(sum(row[p]) for p in ("EXEC", "PANEL")) for row in samples]
    common = [[min(a, b) for a, b in zip(row["EXEC"], row["PANEL"], strict=True)] for row in samples]
    return dict(samples=len(samples),
                commonByStage={key: distribution([row[i] for row in common]) for i, key in enumerate(names)},
                smallerPurposeTotal=distribution(totals),
                pooledUpperBound={label: sum(k >= sum(LOADS[label]) for k in totals)
                                  for label in ("fourContestedDealers", "independentMaxima")})


def review(history, root, profile, suffix):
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
    blocks, bodies = extend(root, suffix, rows[len(prefix)-1:], blocks, bodies)
    checked.update(verify_bodies(binary, {k: b for k, b in bodies.items() if k not in checked}))
    require(set(checked) == set(bodies), "incomplete body verification")
    merges, clocks = edges(rows, blocks, checked), ClockReplay(rows, blocks, checked)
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
                witnesses.append([origin, rows[end][0]])
        checks[name] = dict(firstGaps=result, distinctEdges=len({h for _, h in witnesses}), witnessSha256=digest(witnesses))
    # Match the unmodified post-switch denominator. Use all later headers
    # for rejoin and publication checks, never cut off the suffix at the last origin.
    projections = {}
    rates = {k: stage_rates(p) for k, p in plans["ready"]["phases"].items()}
    width = plans["ready"]["paidLimits"]["finalDaa"]
    for name, trial in plans.items():
        require(rates == {k: stage_rates(p) for k, p in trial["phases"].items()}
                and width == trial["paidLimits"]["finalDaa"], "different capacity or deadline")
        rounds = trial["relativeRounds"]
        deadlines = {}
        for purpose in ("EXEC", "PANEL"):
            for index, cut_blue in enumerate(rounds[purpose]["vssAndFreezeBlue"]):
                release = rounds["EXEC" if index < 5 else purpose]["releaseFromDaa"]
                deadlines[cut_blue] = min(release, deadlines.get(cut_blue, release))
        offsets = sorted(deadlines)
        projections[name] = project(rows, merges, offsets, [deadlines[n] for n in offsets],
                                    clocks, plan=rounds, origins=outcome["trials"][name]["origins"])
    replay = clocks.run(binary, profile, rates, width, record_slots=True)
    for name, g in projections.items():
        slots = g.pop("stageCapacity", [])
        require(len(slots) == g["timingOnly"], "missing stage samples")
        if slots:
            g["capacityLimits"] = capacity_limits(slots)
        require(g["exactObserved"] == outcome["trials"][name]["exactTwelve"]
                and g["clockConsistentWithDeferral"] + g["clockChanged"] + g["traceUnsupported"]
                == g["projectedWithDeferral"], "unaccounted clock replay")
        require(sum(g[k] for k in ("lateClose", "panelBeforeExecRelease", "tooFewChildren", "noIntakeRoom",
                                    "noJointReady", "noPanelPublication", "incompleteTail", "lateFinal", "timingOnly"))
                == g["clockConsistentWithDeferral"], "unclassified deferral")
    for name, row in checks.items():
        require(sum(row["firstGaps"].values()) == outcome["trials"][name]["earliestFinal"], "unaccounted first gap")
    return dict(outcome, checks=checks, headerPeers=4, fullTraceSha256=full["traceSha256"],
                bodyPeers=3, bodies=len(bodies), bodyEndDaa=rows[-1][2], checkedSha256=digest(checked), clock=replay,
                firstGapAssumesImmediateRejoin=True, pairedProjections=projections,
                fixedOrderAndColors=True, actualDuties=False, fullRecoveryVerified=False)


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), indent=2))
