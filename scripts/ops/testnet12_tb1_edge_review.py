"""Offline sensitivity of a *new*, unsigned TB1 schedule. No transaction or rule export.

Anchor the start of each lane to a selected receipt, never to an RPC tip.
A phase ends at a precommitted selected-edge ordinal. Its DAA cap is an
independent veto. Changing one Blue increment cannot remove a phase end.
This only tests timing. No assumption of vote, signature or capacity admission.
"""
from dataclasses import dataclass
from itertools import pairwise

from testnet12_public_fence_preflight import require
from testnet12_tb1_ready_room import LOADS


@dataclass(frozen=True)
class Lane:
    start_edges: int
    phase_edges: tuple[int, int, int, int]
    freeze_from_daa: int
    release_daa: int
    end_daa: int
    max_edges: int
    first_freeze: int | None = None
    min_blue: tuple[int, ...] = (0,)*6


def project(rows, accepted, lane, rates, *, busy=()):
    """Rows are (block, Blue, DAA, time, selectedParent, ...), starting at acceptance.

    DAA bounds are absolute. Only the selected parent path matters. A later
    free block must not repair an occupied freeze. A prefix alone cannot
    authorize progress. Indices are local to this review, never wire input.
    """
    require(isinstance(lane, Lane) and len(lane.phase_edges) == len(rates) == 4, "bad lane")
    numbers = (lane.start_edges, *lane.phase_edges, lane.freeze_from_daa, lane.release_daa,
               lane.end_daa, lane.max_edges, *rates)
    require(all(type(n) is int and 0 < n < 2**64 for n in numbers)
            and lane.freeze_from_daa < lane.release_daa < lane.end_daa
            and lane.max_edges <= 1000000, "invalid edge or DAA limits")
    require(rows and accepted and rows[0][0] == accepted, "wrong receipt")
    span = rows[:lane.max_edges+1]
    require(all(r[0] and all(type(n) is int and 0 <= n < 2**64 for n in r[1:3]) for r in span)
            and len({r[0] for r in span}) == len(span)
            and all(a[0] == b[4] and a[1] < b[1] and a[2] <= b[2] for a,b in pairwise(span)),
            "broken selected path")
    def result(reason, **fields):
        return dict(status=reason, signingAuthorized=False, **fields)
    positions = [lane.start_edges]
    for count, rate, need in zip(lane.phase_edges, rates, LOADS["independentMaxima"], strict=True):
        if count * rate < need:
            return result("stageCapacity")
        positions.append(positions[-1]+count)
    # The freeze decision can first observe the last phase on a later edge.
    if positions[-1] >= lane.max_edges:
        return result("edgeLimit")
    first = lane.first_freeze if lane.first_freeze is not None else positions[-1]+1
    require(type(first) is int and positions[-1] < first <= lane.max_edges
            and len(lane.min_blue) == 6 and all(type(b) is int and 0 <= b < 2**64 for b in lane.min_blue),
            "invalid freeze edge or Blue floors")
    floors = dict(zip(positions, lane.min_blue[:5], strict=True))
    if span[0][2] >= lane.release_daa:
        return result("expired")
    for i in range(1, len(span)):
        if span[i][2] >= lane.release_daa:
            return result("expired")
        if span[i][1] < floors.get(i, 0):
            return result("blueFloor", failedEdge=i)
        if i >= first and span[i][2] >= lane.freeze_from_daa and span[i][1] >= lane.min_blue[5]:
            if i in busy:
                return result("occupiedFreeze")
            return result("timingOnly", phaseEdges=positions, freezeEdge=i)
    return result("edgeLimit" if len(span) > lane.max_edges else "pending")


def successor_trace(rows, accepted, rules, services, result_blue, service_from, shift, *, busy):
    """Review one fixed hypothetical shift. A planner must never pick a shift from this result."""
    require(len(services) == 3 and type(shift) is int and 0 <= shift <= rules["max_shift"] <= 15
            and type(result_blue) is int and type(service_from) is int
            and 0 < result_blue < rows[0][1] and 0 < service_from <= rows[0][2], "invalid successor origin")
    lanes = {}
    for i, name in enumerate(("EXEC", "PANEL", "ROLE")):
        s = services[i]
        start, end = rules["daa_after_start"][i]
        release = service_from + start
        lane = Lane(s["start_edges"], tuple(s["phase_edges"]), release - s["freeze_lead_daa"],
                    release, service_from + end, s["max_edges"], s["first_freeze"],
                    tuple(result_blue + shift + n for n in rules["blue_after_result"][i]))
        lanes[name] = project(rows, accepted, lane, s["rates"], busy=busy)
    return lanes


def compare_openings(trace, rates, origins, *, respect_busy, occupied_indices=None):
    """First generation only. Compare identical origins with/without conflicting carriers.

    Constants in this experiment are unsigned and deliberately independent
    of the Blue schedule. Do not feed them into any request builder.
    """
    from collections import Counter
    from testnet12_tb1_cut_bodies import intake
    from testnet12_tb1_carrier_screen import screen

    counts = {name: Counter() for name in ("EXEC", "PANEL", "ROLE", "paidTiming")}
    shared = Counter()
    require(type(respect_busy) is bool and origins and len(set(origins)) == len(origins), "bad comparison")
    if occupied_indices is not None:
        require(respect_busy and type(occupied_indices) in (set, frozenset)
                and all(type(n) is int and 0 <= n < len(trace) for n in occupied_indices),
                "invalid selected occupancy")
    for i in origins:
        require(type(i) is int and 0 <= i < len(trace), "bad origin")
        rows = trace[i:i+900]
        busy = {n for n,x in enumerate(rows) if x[5] > 1 or x[6] != "LEGACY_HEARTBEAT"} if respect_busy else set()
        if occupied_indices is not None:
            busy = {n for n in range(len(rows)) if i+n in occupied_indices}
        base = rows[0][2]
        plan, positions, windows, role_phases = {}, {}, {}, []
        for name, begin, lo, hi in (("PANEL",36,144,152), ("EXEC",135,136,143), ("ROLE",287,284,316)):
            lane = Lane(begin, (48,16,16,16), base+lo-2, base+lo, base+hi, 800)
            if name == "ROLE":
                start = begin + 1
                for width, rate, records in zip(lane.phase_edges, rates[name], LOADS["independentMaxima"], strict=True):
                    require(type(rate) is int and rate > 0, "invalid ROLE rate")
                    role_phases.append((start, start+width, (records+rate-1)//rate))
                    start += width
            test = project(rows, rows[0][0], lane, rates[name], busy=busy)
            counts[name][test["status"]] += 1
            if test["status"] == "timingOnly":
                edges = test["phaseEdges"] + [test["freezeEdge"]]
                positions[name] = edges
                windows[name] = (base+lo, base+hi)
                plan[name] = dict(vssAndFreezeBlue=[rows[j][1]-rows[0][1] for j in edges],
                                  releaseFromDaa=lo, deadlineExclusiveDaa=hi)
        status = "noFreeze"
        if "EXEC" in plan and "PANEL" in plan:
            status = intake([x[:4] for x in rows], 0, {}, plan, Counter(), rates, 16,
                            occupied=busy, local_packets=True, fresh_registration=True)
        counts["paidTiming"][status] += 1
        if status != 'timingOnly':
            shared[status] += 1
            continue
        # Protect ROLE demand even when its future freeze is not yet observable.
        paid = ("EXEC", "PANEL")
        report = screen(rows, {k: positions[k] for k in paid}, rates,
                        {k: windows[k] for k in paid}, occupied=busy,
                        protected=set(range(role_phases[-1][1], len(rows))), role_phases=role_phases,
                        final_width=16)
        shared[report["status"]] += 1
    return dict(origins=len(origins), respectBusy=respect_busy, outcomes=counts, sharedCarrierScreen=shared, signingAuthorized=False,
                occupancy="explicitSensitivity" if occupied_indices is not None else
                ("conservativeHeader" if respect_busy else "ignoreOccupancy"))


if __name__ == "__main__":
    import hashlib
    import json
    import sys
    from pathlib import Path
    from testnet12_tb1_ready_room import stage_rates
    import testnet12_tb1_generation as g

    raw = Path(sys.argv[1]).read_bytes()
    require(hashlib.sha256(raw).hexdigest() == "c56612ccd76cdf8373b70d7ac931e4eb139aadb4320bf0a6043848eeb272e9b4",
            "different trace")
    trace = json.loads(raw)["trace"]
    require(len(trace) == 4200 and all(x[0] == y[4] and x[1] < y[1] and 0 <= y[2]-x[2] <= 1
                                      for x,y in pairwise(trace)), "bad trace")
    profile = g.preview.inputs()[2]
    rates = {name: stage_rates(profile["phases"][name]) for name in g.PURPOSES}
    origins = [i for i,x in enumerate(trace) if i and x[2]+6*316+12 <= trace[-1][2]]
    require(len(origins) == 383, "different origins")
    print(json.dumps([compare_openings(trace, rates, origins, respect_busy=b) for b in (False,True)], indent=2))
