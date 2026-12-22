"""Unsigned multi-generation selected-edge experiment. No profile or signing output.

Each origin stays on a single contiguous path. Each successor starts its
phase count at the child observing CHO. Service boundaries never slide.
No extrapolation, retries at a later origin, or dependence on local time.
"""
from collections import Counter

from testnet12_public_fence_preflight import require
from testnet12_tb1_cut_bodies import intake, role_publication
from testnet12_tb1_edge_review import Lane, project

# Same unadopted G1 comparison as compare_openings. Service stride and
# normal opening window refer only to the isolated 316-DAA experiment.
SLOTS = (("PANEL", 36, 144, 152), ("EXEC", 135, 136, 143), ("ROLE", 287, 284, 316))
SERVICE = 316
NORMAL_WINDOW = 4
BOUND = 800


def _next(rows, close, start, busy, lag):
    stop = start + SERVICE
    publication = role_publication(rows, close, start+284, stop, busy, lag)
    if publication is None:
        return "noRolePublication", None
    if publication in busy:
        return "occupiedResult", None
    # The result must be observed before four key bindings and HCR.
    candidate = publication + 2
    for _ in range(5):
        while candidate < len(rows) and candidate in busy:
            candidate += 1
        if candidate >= len(rows) or rows[candidate][2] >= stop:
            return "missingKeysOrHcr", None
        candidate += 1
    # One child after HCR. CHO is itself observed in a separate child.
    for i in range(candidate+1, len(rows)-1):
        if rows[i][2] >= stop + NORMAL_WINDOW:
            return "expiredStart", None
        if rows[i][2] >= stop and i not in busy:
            return "observed", i+1
    return "incompleteStart", None


def replay_origin(trace, rates, origin, occupied, lags):
    """Return independent ROLE and paid bottlenecks; a paid miss cannot stop ROLE."""
    require(type(origin) is int and 0 <= origin < len(trace) and lags and
            all(type(n) is int and n >= 0 for n in lags), "invalid origin or lags")
    require(isinstance(occupied, (set, frozenset)) and
            all(type(i) is int and 0 <= i < len(trace) for i in occupied), "invalid occupied indices")
    result = []
    current = origin
    first = trace[origin][2]
    for generation, lag in enumerate(lags):
        start = first + generation*SERVICE
        rows = trace[current:current+BOUND+1]
        busy = {i-current for i in occupied if current <= i < current+len(rows)}
        row = dict(anchor=current, startDaa=start, anchorDaa=rows[0][2], paid="notReached")
        result.append(row)
        if generation == 0 and (0 in busy or sum(i not in busy for i in range(2, min(36, len(rows)))) < 4):
            row["role"] = "noInitialRoom"
            break
        plan = {}
        for name, begin, lo, hi in SLOTS:
            lane = Lane(begin, (48,16,16,16), start+lo-2, start+lo, start+hi, BOUND)
            test = project(rows, rows[0][0], lane, rates[name], busy=busy)
            row[name] = test["status"]
            if test["status"] == "timingOnly":
                edges = test["phaseEdges"] + [test["freezeEdge"]]
                row[name+"Close"] = current+edges[-1]
                plan[name] = dict(vssAndFreezeBlue=[rows[i][1]-rows[0][1] for i in edges],
                                  releaseFromDaa=start+lo-rows[0][2], deadlineExclusiveDaa=start+hi-rows[0][2])
        if "EXEC" in plan and "PANEL" in plan:
            row["paid"] = intake([x[:4] for x in rows], 0, {}, plan, Counter(), rates, 16,
                                 occupied=busy, local_packets=True, fresh_registration=True)
        else:
            row["paid"] = "noFreeze"
        if "ROLE" not in plan:
            row["role"] = row["ROLE"]
            break
        status, child = _next(rows, row["ROLEClose"]-current, start, busy, lag)
        row["role"] = status
        if child is None:
            break
        current += child
        row["successorChild"] = current
    return dict(stages=result, roleThrough=sum(r["role"] == "observed" for r in result),
                allPaidTiming=len(result) == len(lags) and all(r["paid"] == "timingOnly" for r in result),
                admissionProven=False, signingAuthorized=False)


def mass_pressure(trace, inventory, meter, partition, extra=(0, 0)):
    """Sensitivity only. Assume the entire TB1 envelope on each packet edge.

    This is not admission. The two non-contextual masses omit inputs, other
    reservation columns and actual packet selection. The meter is the output
    of testnet12_tb1_mass.rs over the same audited RC3 bodies, in trace order.
    """
    def pair(values):
        require(len(values) == 2 and all(type(x) is int and 0 <= x < 2**64 for x in values),
                "invalid mass envelope")
        return values

    header = next(meter, {})
    limit = header.get("limit")
    require(type(limit) is int and limit > 0, "missing block mass")
    cost = [a+b for a, b in zip(pair(partition), pair(extra), strict=True)]
    require(max(cost) <= limit, "envelope exceeds block mass without traffic")
    wanted = (i for i, row in enumerate(trace) if row[5] > 1 or row[6] != "LEGACY_HEARTBEAT")
    busy = set()
    for i, verified, measured in zip(wanted, inventory, meter, strict=True):
        row = trace[i]
        txs = measured["txs"]
        require(i == verified["index"] and row[0] == verified["block"] == measured["block"]
                and row[2] == measured["daa"] and len(txs)+1 == row[5]
                and len(verified["lifecycleTags"]) == measured["lifecycle"] == len(txs),
                "meter and verified RC3 lifecycle bodies disagree")
        load = [pair(tx[2:4]) for tx in txs]
        if any(sum(tx[k] for tx in load) + cost[k] > limit for k in range(2)):
            busy.add(i)
    return busy


def reservation_overlap(trace, stages, profile, retention):
    """Retrospective partition check, not a forward-looking reservation.

    Use actual selected scores at the projected cuts. Before a new contract
    can rely on this, require worst-case capacity *before* those scores exist.
    The initial table is empty, so no pre-existing duties can be inferred.
    """
    from testnet12_tb1_generation_calendar import fits, tb
    require(stages and type(retention) is int and retention >= 0, "invalid reservation projection")
    prior = []
    for generation, row in enumerate(stages):
        index = row["anchor"]
        require(row["role"] == "observed" and row["paid"] == "timingOnly" and
                row["startDaa"] == stages[0]["startDaa"] + generation*SERVICE and
                (not generation or stages[generation-1]["successorChild"] == index), "broken handover sequence")
        blue, daa = trace[index][1:3]
        require(row["anchorDaa"] == daa, "different receipt DAA")
        plan = {}
        for name, begin, lo, hi in SLOTS:
            points = [index+begin+n for n in (0,48,64,80,96)]
            close = row[name+"Close"]
            require(points[-1] < close < row["successorChild"] and
                    row["startDaa"]+lo-2 <= trace[close][2] < row["startDaa"]+lo and
                    (close == points[-1]+1 or trace[close-1][2] < row["startDaa"]+lo-2),
                    "not the first eligible freeze")
            plan[name] = dict(vssAndFreezeBlue=[trace[i][1] for i in points+[close]],
                              releaseFromDaa=row["startDaa"]+lo, deadlineExclusiveDaa=row["startDaa"]+hi)
        end = row["startDaa"] + SERVICE + retention
        prior.append(tb.assignment_windows(profile, dict(rounds=plan, evidenceUntilExclusive=end), blue, daa))
        if not fits(profile, prior, blue, daa):
            return generation+1, prior
    return None, prior


def close_pressure(trace, stages, reservations, measured, limit, court=(0, 0)):
    """Overlay admitted stage envelopes on observed non-coinbase transaction masses.

    Reports counterfactual close pressure, without choosing a replacement
    block. Include every retained generation; their windows are half-open.
    No conclusion about actual packet fit, spend conflicts or acceptance.
    """
    require(len(stages) == len(reservations) and type(limit) is int and limit > 0, "invalid projection")
    require(len(court) == 2 and all(type(v) is int and 0 <= v <= limit for v in court), "invalid Court shape")
    conflicts = []
    for generation, row in enumerate(stages, 1):
        for name, *_ in SLOTS:
            i = row[name+"Close"]
            data = trace[i]
            require(data[5] == 1 or i in measured, "missing non-coinbase measurements")
            base = measured.get(i, (0,0,0))
            require(len(base) == 3 and all(type(n) is int and n >= 0 for n in base), "invalid measured loads")
            total = [a+b for a,b in zip(court, base[:2], strict=True)]
            active = []
            for source, axes in enumerate(reservations[:generation], 1):
                for axis, (windows, value, width) in enumerate(zip(axes, data[1:3], (6,3), strict=True)):
                    for j, (lo, hi, cost) in enumerate(windows):
                        if lo <= value < hi and any(cost[:2]):
                            active.append((source, axis, j//width, j%width+axis*6, *cost[:2]))
                            for k in range(2):
                                total[k] += cost[k]
            if max(total) > limit:
                conflicts.append(dict(generation=generation, purpose=name, index=i, ordinary=base[:2],
                                      court=court, active=active, mass=total))
    return conflicts
