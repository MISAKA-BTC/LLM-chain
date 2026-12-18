"""Read-only TB1 diagnostic. Keep all five signed VSS cuts even on the no-complaint path."""
from itertools import pairwise
import json
from pathlib import Path
import sys

from testnet12_tb1_rolling_review import (
    COMMON_SIGNATURE_BYTES, E, PURPOSES, carrier_load, digest, distribution,
    double_blue_preview, public_vss_shapes, read, require, samples, validate_trial,
)


# Counts of distinct usable records per (complaint, correction, consistent, ready).
# Four dealers, four holders, f=1. A dealer with complaints needs 3 consistent
# holders. A revealed holder cannot also be consistent for that dealer. A
# complaint-free dealer needs neither corrections nor consistency messages.
# Independent stage maxima remain the conservative public reservation check.
LOADS = {
    "minimum": (0, 0, 0, 9),
    "allReady": (0, 0, 0, 16),
    "oneContestedDealer": (1, 1, 3, 16),
    "fourContestedDealers": (48, 4, 12, 16),
    "independentMaxima": (48, 16, 16, 16),
}


def stage_rates(phases):
    shapes = public_vss_shapes(COMMON_SIGNATURE_BYTES)
    require(tuple(n for _, n, _ in shapes) == LOADS["independentMaxima"], "different roster or bounds")
    rates = []
    for i, (_, _, size) in enumerate(shapes, 1):
        load = carrier_load(1, size)
        row = phases[i]
        rate = min(row[0] // load["computeMass"], row[1] // load["transientMass"], row[4] // size)
        require(rate > 0, "carrier does not fit the signed partition")
        rates.append(rate)
    return rates


def scan(trace, windows):
    """Translate a fixed set of relative cuts over selected origins. No interpolation."""
    require(trace and all(x[1] < y[1] and x[2] <= y[2] for x, y in pairwise(trace)), "invalid selected order")
    positions = {row[1]: i for i, row in enumerate(trace)}
    previous = -1
    for cuts, rates in sorted(windows):
        require(len(cuts) == 5 and cuts[0] >= 0 and cuts[0] >= previous
                and all(x < y for x, y in pairwise(cuts)), "unordered or overlapping windows")
        require(len(rates) == 4 and min(rates) > 0, "invalid rates")
        previous = cuts[-1]
    require(previous > 0, "missing windows")
    capacity = []
    complete = 0
    for base in positions:
        if base + previous > trace[-1][1]:
            break
        complete += 1
        if any(base + x not in positions for cuts, _ in windows for x in cuts):
            continue
        # (start, end], one selected body per edge. Side blocks cannot carry a
        # record for this scan. Disjoint windows let us use the per-stage minimum.
        capacity.append(tuple(min((positions[base + cuts[i+1]] - positions[base + cuts[i]]) * rates[i]
                                  for cuts, rates in windows) for i in range(4)))
    return dict(complete=complete, exact=len(capacity),
                readySlots=distribution([slots[3] for slots in capacity]),
                withRoom={name: sum(all(a >= b for a, b in zip(slots, need, strict=True)) for slots in capacity)
                          for name, need in LOADS.items()})


def evaluate(trace, preview):
    windows = {p: (preview["relativeRounds"][p]["vssAndFreezeBlue"][:5], stage_rates(preview["phases"][p]))
               for p in PURPOSES}
    result = {}
    for purpose, (cuts, rates) in windows.items():
        result[purpose] = scan(trace, [([x-cuts[0] for x in cuts], rates)])
    # Joint rows share a single origin, including each purpose's original lead.
    result["execAndPanel"] = scan(trace, [windows["EXEC"], windows["PANEL"]])
    result["all"] = scan(trace, list(windows.values()))
    return result


def review(history, extension, report):
    data = read(report)
    pin = read(E / "tb1-rolling-308.json")
    shared, point = data["native"]["sharedSeats"], data["observation"]["point"]
    validate_trial(shared, point)
    require(pin["auditSha256"] == data["auditSha256"] and pin["captures"][-1]["nativeInputSha256"] == data["nativeInputSha256"]
            and pin["relativeRounds"] == shared["compactPreview"]["relativeRounds"], "different native trial")
    recent = samples([read(history/f"time{i}.json.gz") for i in (0, 1, 3)], point)
    more = read(extension / "trace.json")
    require(digest(recent) == pin["traceSha256"] and digest(more) == pin["extensionSha256"]
            and recent[0] == more[0], "different selected history")
    trace = recent[::-1] + more[1:]
    stop = read(E/"linux-start-286.json")["after3"]["block"]
    index = next(i for i, row in enumerate(trace) if row[0] == stop)
    trials = {"paid": shared["paidPreview"], "double": double_blue_preview(shared), "compact": shared["compactPreview"]}
    results = {}
    for name, preview in trials.items():
        results[name] = {}
        for section, rows in (("extended", trace), ("sinceStop", trace[index:])):
            out = evaluate(rows, preview)
            prior = pin["comparisons"][name]["independentRoleScans"][section]
            role = out["ROLE"]
            require((role["complete"], role["exact"], role["withRoom"]["independentMaxima"]) ==
                    (prior["complete"], prior["exact"], prior["fullStageRoom"]), "changed independent ROLE baseline")
            results[name][section] = out
    return dict(traceSha256=digest(recent), extensionSha256=digest(more), fromDaa=trace[0][2], toDaa=trace[-1][2],
                selectedHeaders=len(trace), loads=LOADS, results=results,
                scope="Selected positions and otherwise empty stage partitions only. No DAA, freeze, propagation or service check.",
                signingInput=False, activation=False, actualDelivery=False)


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), indent=2))
