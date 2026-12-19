"""Offline necessary EXEC/PANEL timing conditions. No signing or schedule selection."""
from bisect import bisect_left
from collections import Counter, defaultdict
import json

from testnet12_tb1_rc3_room import cycle, observed_cuts, repeat_scores
from testnet12_tb1_native_preview import E, read
from testnet12_registrant_observation import digest
from testnet12_public_fence_preflight import require, uint
from tb1_common_recovery_request import PAID_FINAL_CHILDREN, earliest_paid_final, earliest_publication, original_intake_room


def _close_options(rows, rounds, width, service, generations, lifecycle, local_packets):
    """Return one iterator per eligible recovery origin, retaining its exact DAA phase."""
    ex, panel = rounds["EXEC"], rounds["PANEL"]
    first, second = ex["releaseFromDaa"], panel["releaseFromDaa"]
    end = panel["deadlineExclusiveDaa"]
    require(all(uint(v) for v in (first, second, width, end, service, ex["deadlineExclusiveDaa"]))
            and 0 < second-width < first < ex["deadlineExclusiveDaa"] <= second < end <= service == 368,
            "invalid paid windows")
    # Allow one DAA advance per required child beyond the final possible certificate.
    trace, steps, _ = repeat_scores(rows, (generations-1)*service+end+PAID_FINAL_CHILDREN, 1)
    daa = [r[2] for r in trace]

    occupied = set()
    if lifecycle is not None:
        require(len(lifecycle) == len(steps) and all(type(v) is bool for v in lifecycle),
                "one lifecycle flag per selected edge required")
        occupied = {j for j in range(len(trace)) if lifecycle[(j-1) % len(steps)]}

    def options(i, offset):
        base = daa[i]+offset
        lo, split, hi = (bisect_left(daa, base+n) for n in (second-width, first, second))
        for p in range(split, hi):
            pub = earliest_publication(trace, p, base+second, base+end, len(trace), occupied=occupied)
            final = earliest_paid_final(trace, pub, occupied=occupied if local_packets else ())
            if final is None:
                continue
            # The signed Final DAA bound is inclusive.
            for a in range(lo, min(split, p-8)):
                if daa[final] > daa[a]+width:
                    continue
                if original_intake_room(trace, a, p, base+first, base+ex["deadlineExclusiveDaa"],
                                        occupied=occupied, local_packets=local_packets) is not None:
                    yield trace[a][1]-trace[i][1], trace[p][1]-trace[i][1]

    def choices(origin):
        for generation in range(generations):
            yield set(options(origin, generation * service))

    for i in range(len(steps)):
        if i not in occupied:
            yield choices(i)


def independent_closes(rows, rounds, width, service, *, generations, lifecycle=None, local_packets=False):
    """Optimistic per-generation bound with NO fixed Blue stride or prior success.

    Each pair is measured from the original recovery block. A disjoint set at
    a given generation rules out a common pair even before enforcing the
    precommitted stride, ROLE, preparation and actual block resources.
    """
    require(uint(generations) and 2 <= generations <= 4, "invalid paid horizon")
    allowed = [set() for _ in range(generations)]
    for choices in _close_options(rows, rounds, width, service, generations, lifecycle, local_packets):
        for pairs, valid in zip(allowed, choices, strict=True):
            pairs.update(valid)
    return tuple(allowed)


def rolling_closes(rows, rounds, width, service, *, generations, lifecycle=None, local_packets=False):
    """Necessary EXEC/PANEL conditions at a single origin and a single signed stride.

    Each counter after the first is keyed by (EXEC, PANEL, Blue stride) at
    generation zero. No later generation may restart its calendar or choose
    another rotation. Busy flags describe the child terminating each edge.
    """
    require(uint(generations) and 2 <= generations <= 4, "invalid paid horizon")
    counts = [Counter() for _ in range(generations)]
    for choices in _close_options(rows, rounds, width, service, generations, lifecycle, local_packets):
        initial = next(choices)
        counts[0].update(initial)
        by_gap = defaultdict(list)
        for a, p in next(choices):
            by_gap[p-a].append(a)
        alive = {(a, p, successor-a) for a, p in initial for successor in by_gap[p-a] if successor > a}
        counts[1].update(alive)
        for generation in range(2, generations):
            if not alive:
                break
            valid = next(choices)
            alive = {(a, p, stride) for a, p, stride in alive
                     if (a+generation*stride, p+generation*stride) in valid}
            counts[generation].update(alive)
    return tuple(counts)


def rc3_close_ranges():
    """Compare two observed periods, including an optimistic empty-body control."""
    from testnet12_tb1_native_preview import late_exec_rounds
    data = read(E/"tb1-rc3-room-603.json")
    require(digest(data) == "497f0b5b4b60d6067d6eabc0eefe9d1e99d1aa22f1db5db3c2558a472d89e490"
            and data["peers"] == 4 and data["finalWidth"] == 16, "changed RC3 observations")
    scores = data["selectedScores"]
    plan = late_exec_rounds()

    def limits(pairs):
        def interval(values):
            return [min(values), max(values)]
        return dict(exec=interval([a for a, _ in pairs]), panel=interval([p for _, p in pairs]),
                    pairs=len(pairs)) if pairs else None

    def compare_periods(traffic):
        def period(start):
            occupied = data["occupied"][start+1:] if traffic else None
            return independent_closes(scores[start:], plan, data["finalWidth"], 368,
                                      generations=4, lifecycle=occupied, local_packets=True)
        return [dict(generation=g, withMerges=limits(wide), recent=limits(recent), sharedPairs=len(wide & recent))
                for g, (wide, recent) in enumerate(zip(period(2), period(94), strict=True), 1)]

    return dict(observedOccupancy=compare_periods(True), empty=compare_periods(False), signed=False,
                source=digest(data), starts=[2, 94], serviceDaa=368, rounds=plan, finalWidth=data["finalWidth"],
                scope="Unsigned ordinary CLI timing. Repeat each suffix separately. Absolute Blue offsets from "
                      "recovery. Independent generations ignore earlier failures, fixed stride, votes and Mass. "
                      "Intersect exact pairs, not interval endpoints. No prediction or adoption.")


def paired_closes(rows, rounds, width, service):
    """Count exact close pairs per rotation, without assuming any other service fits."""
    return rolling_closes(rows, rounds, width, service, generations=2)


def compare(windows, trials):
    require(windows and trials, "missing cadence inputs")
    ref = next(iter(trials.values()))

    def terms(t):
        return t["finalWidth"], t["daaStride"], {
            k: (r["releaseFromDaa"], r["deadlineExclusiveDaa"]) for k, r in t["relativeRounds"].items()}

    require(all(terms(t) == terms(ref) for t in trials.values()), "different deadlines")
    result = {}
    possible, shared = [], {}
    for key, rows in windows.items():
        hits, both = paired_closes(rows, ref["relativeRounds"], ref["finalWidth"], ref["daaStride"])
        shared[key] = set(both)
        possible.append(set(hits))
        ranges = {name: [min(vals), max(vals)] for name, vals in
                  zip(("EXEC", "PANEL"), zip(*hits))}
        cases = {}
        for label, t in trials.items():
            plan = t["relativeRounds"]
            pair = tuple(plan[k]["vssAndFreezeBlue"][-1] for k in ("EXEC", "PANEL"))
            run = cycle(rows, plan, (t["blueStride"], t["daaStride"]), t["phases"], t["finalWidth"])
            counts = [g["continuing"] for g in run["generations"]]
            bounds = [hits[pair], both[(*pair, t["blueStride"])]]
            require(all(x <= y for x, y in zip(counts, bounds)), "timing bound below complete trial")
            cases[label] = dict(pair=list(pair), timingOnlyOrigins=bounds, throughTwo=counts)
        result[key] = dict(startDaa=rows[0][2], endDaa=rows[-1][2], rotations=len(rows)-1,
                           blue=rows[-1][1]-rows[0][1], ranges=ranges, pairs=len(hits),
                           pairAndStrideCount=len(both), strides=sorted({k[2] for k in both}), cases=cases)
    overlaps = {left: {right: len(shared[left] & shared[right]) for right in list(shared)[i+1:]}
                for i, left in enumerate(shared) if i+1 < len(shared)}
    return dict(windows=result, commonPairAndStrideCounts=overlaps,
                commonPairs=len(set.intersection(*possible)), signingInput=False, adopted=False,
                scope="Repeated score increments without deferral. Counts are overlapping rotations. "
                      "Paired closes exclude preparation, seats and mass. No live success or probability.")


def review(history):
    scores = history["selectedScores"]
    require(digest(scores) == history["selectedScoresSha256"] and len(scores) == 95
            and scores[0] == history["fromBoundary"]
            and scores[-1][:3] == [history["end"]["point"][k] for k in ("block", "blue", "daa")]
            and [scores[i][2] for i in (0, 2, 58, 82, 94)] == [32101, 32102, 32130, 32142, 32148],
            "wrong RC3 history")
    trials = {k: read(E/f"tb1-rc3-room-{k}.json") for k in ("464", "465")}
    require(all(digest(t) == history["trials"][k]["templateSha256"] for k, t in trials.items()),
            "wrong trial inputs")
    for trial_id, t in trials.items():
        require(observed_cuts(scores, t["relativeRounds"]) == history["trials"][trial_id]["observed"],
                "inconsistent measured coverage")
    windows = dict(fromBoundary=scores, afterAttempts=scores[2:], earlier=scores[2:59],
                   following=scores[58:], recent=scores[82:])
    return compare(windows, trials)


if __name__ == "__main__":
    print(json.dumps(review(read(E/"tb1-rc3-history-478.json")), indent=2, sort_keys=True))


def service_bound():
    """Necessary third-generation EXEC bounds for aligned, equally spaced services.

    Compare the same two repeated RC3 suffixes as rc3_close_ranges. No choice
    of stride, origin or packet occupancy is assumed to help the lower bound.
    """
    from testnet12_tb1_native_preview import late_exec_rounds
    data = read(E/"tb1-rc3-room-603.json")
    require(digest(data) == "497f0b5b4b60d6067d6eabc0eefe9d1e99d1aa22f1db5db3c2558a472d89e490"
            and data["peers"] == 4 and data["finalWidth"] == 16, "changed RC3 observations")
    plan = late_exec_rounds()
    minimum = plan["ROLE"]["deadlineExclusiveDaa"]
    release = plan["EXEC"]["releaseFromDaa"]
    panel = plan["PANEL"]["releaseFromDaa"]
    scores = data["selectedScores"]
    # First selected header at PANEL release, then freeze, batch, publication,
    # and the ordinary approval/Final children. Delays can only increase DAA.
    children = 3 + PAID_FINAL_CHILDREN
    _, _, period = repeat_scores(scores[2:], 1, 1)
    horizon = 2*(minimum+period) + panel + children
    trace, steps, _ = repeat_scores(scores[2:], horizon, 1)
    _, recent, _ = repeat_scores(scores[94:], 1, 1)
    require(all(b == 1 and d + recent[i-1][1] == 1 for i, (b, d) in enumerate(recent)),
            "recent cycle is not alternating")
    daa = [r[2] for r in trace]
    advance = min(daa[i+children]-daa[i] for i in range(1, len(steps)+1) if daa[i] > daa[i-1])
    earliest = panel + advance - data["finalWidth"]
    # Moving the service by one whole wide period shifts generation three
    # by two periods. The recent alternating trace gains exactly 4*period Blue.
    gain = 2*sum(b for b, _ in steps) - 4*period
    require(gain >= 0 and 0 < earliest < release, "invalid extrapolation")
    def bounds(service):
        low = min(trace[bisect_left(daa, daa[i]+2*service+earliest)][1]-trace[i][1] for i in range(len(steps)))
        high = 2*(2*service+release)-1
        return dict(serviceDaa=service, mergeMinimumBlue=low, recentMaximumBlue=high, gap=low-high)

    cases = [bounds(service) for service in range(minimum, minimum+period)]
    return dict(source=digest(data), starts=[2, 94], generation=3, minServiceDaa=minimum,
                finalChildrenAfterRelease=children, minFinalAdvanceDaa=advance, earliestExecDaa=earliest,
                servicePeriodDaa=period, extraGapPerPeriodBlue=gain, minimumGap=min(c["gap"] for c in cases),
                first=cases[0], baseline=bounds(368), signed=False,
                scope="Repeated RC3 suffixes, ordinary CLI, same relative release windows and Final width. "
                      "One service length equals each DAA stride. Empty slots allowed. Not a prediction.")
