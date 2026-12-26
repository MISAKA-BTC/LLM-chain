"""Replay the pinned RC3 observations under the ordinary parent-carriage CLI.

Keep the old three-child projections in the evidence directory unmodified.
The actual scores and occupied child slots are inputs, not outcomes.
"""
import json

from tb1_common_recovery_request import PAID_FINAL_CHILDREN
from testnet12_public_fence_preflight import require
from testnet12_registrant_observation import digest
from testnet12_tb1_native_preview import E, read, compact_rounds, late_exec_rounds, COMPACT, LATE_EXEC
from testnet12_tb1_rc3_cadence import review, rolling_closes
from testnet12_tb1_rc3_room import cycle, prefix_once


def replay():
    inputs = {}

    def saved(name):
        row = read(E / name)
        inputs[name] = digest(row)
        return row

    cadence = review(saved("tb1-rc3-history-478.json"))
    worker = saved("tb1-worker-traffic-512.json")
    early = saved(worker["history"])
    middle = saved("tb1-rc3-room-517.json")
    latest = saved("tb1-rc3-room-550.json")
    require(worker["historyDigest"] == digest(early)
            and middle["previous"] == digest(early) and middle["priorOccupancy"] == digest(worker)
            and latest["previous"] == digest(middle) and latest["priorOccupancy"] == digest(middle["occupied"]),
            "different RC3 ancestry")
    history = [(early, worker["occupied"]), (middle, middle["occupied"]), (latest, latest["occupied"])]
    for (snapshot, flags), size in zip(history, (165, 179, 225), strict=True):
        require(snapshot["selectedScores"] == latest["selectedScores"][:size]
                and flags == latest["occupied"][:size] and len(flags) == size
                and snapshot["phases"] == latest["phases"] and snapshot["finalWidth"] == 16,
                "changed scores, occupancy or stage capacity")

    def run(snapshot, flags, plan, i, local=False):
        return cycle(snapshot["selectedScores"][i:], plan, (736, 368), snapshot["phases"], 16,
                     generations=4, lifecycle=flags[i+1:], local_packets=local)

    def once(snapshot, plan, local=False):
        return prefix_once(snapshot["selectedScores"][2:], 92, snapshot["occupied"][2:],
                           plan, (736, 368), snapshot["phases"], 16, local_packets=local)

    def shared(snapshot, flags, local=False):
        bounds = [rolling_closes(snapshot["selectedScores"][i:], compact_rounds(), 16, 368, generations=4,
                                 lifecycle=None if flags is None else flags[i+1:], local_packets=local)
                  for i in (2, 94)]
        return [len(set(a) & set(b)) for a, b in zip(*bounds, strict=True)]

    windows = {k: run(early, worker["occupied"], compact_rounds(), i)
               for k, i in (("full", 2), ("recent", 94), ("additional", 142))}
    shift = saved("tb1-shift-519.json")
    require(shift["historyDigest"] == digest(middle) and shift["windowStartIndices"] ==
            dict(recurring=2, recent=94, increment=164), "wrong trial history")
    shifted = {}
    plans = {COMPACT: compact_rounds(), LATE_EXEC: late_exec_rounds()}
    for key, plan in plans.items():
        require(shift["cases"][key]["plan"] == plan, "changed trial")
        shifted[key] = dict(afterOnePass=once(middle, plan),
                            repeated={k: run(middle, middle["occupied"], plan, i)
                                      for k, i in shift["windowStartIndices"].items()})
    cases = {}
    flags = latest["occupied"]
    for label, local in (("upper", False), ("local", True)):
        case = dict(shared=shared(latest, flags, local))
        for plan in plans.values():
            close = str(plan["EXEC"]["vssAndFreezeBlue"][-1])
            case[close] = {str(i): run(latest, flags, plan, i, local)["generations"] for i in (2, 94)}
            case[close]["once"] = once(latest, plan, local)
        cases[label] = case
    return dict(inputs=inputs, children=PAID_FINAL_CHILDREN, cadence=cadence, windows=windows,
                shifted=shifted, shared={key: shared(middle, mask) for key, mask in
                                         (("noConflicts", None), ("observedLifecycle", middle["occupied"]))},
                cases=cases, stride=[736, 368], width=16, historyDigest=digest(latest), adopted=False,
                signingInput=False, scope="RC3 observed increments repeated at fixed origin. CLI observes PANEL and "
                "approval on separate children. Local packet slots also exclude occupied G14 and Final blocks. "
                "No reserved mass, future timing, eligibility or successful execution inferred.")


if __name__ == "__main__":
    print(json.dumps(replay(), indent=2, sort_keys=True))


def observed_final_slots(*, miner_ms=0, replay_ms=0):
    """Slide only the EXEC-to-Final segment over unmodified RC3 headers."""
    from collections import Counter
    from tb1_common_recovery_request import earliest_paid_final, earliest_publication, original_intake_room
    data = read(E/"tb1-rc3-room-603.json")
    require(digest(data) == "497f0b5b4b60d6067d6eabc0eefe9d1e99d1aa22f1db5db3c2558a472d89e490",
            "changed RC3 history")
    rows = data["selectedScores"]
    require(all(type(x) is int and x >= 0 for x in (miner_ms, replay_ms)), "invalid worker timing")
    timed = bool(miner_ms or replay_ms)
    require(all(a[3] <= b[3] for a, b in zip(rows, rows[1:])), "nonmonotonic header times")
    by_blue = {r[1]: i for i, r in enumerate(rows)}
    plan = late_exec_rounds()
    ex, panel = plan["EXEC"], plan["PANEL"]
    gap = panel["vssAndFreezeBlue"][-1] - ex["vssAndFreezeBlue"][-1]
    width = data["finalWidth"]

    def project(offset, busy):
        counts = Counter()
        elapsed = []
        for a, (_, blue, daa, _) in enumerate(rows):
            if rows[-1][2] <= daa + width:
                continue
            base = daa-offset
            p = by_blue.get(blue+gap)
            release = base+panel["releaseFromDaa"]
            if p is None or rows[p][2] >= release:
                counts["missingOrLatePanelClose"] += 1
                continue
            room = original_intake_room(rows, a, p, base+ex["releaseFromDaa"], base+ex["deadlineExclusiveDaa"],
                                        occupied=busy, local_packets=True)
            if room is None:
                counts["noExecOrOriginalSlot"] += 1
                continue
            if room < miner_ms:
                counts["insufficientMinerTime"] += 1
                continue
            pub = earliest_publication(rows, p, release, base+panel["deadlineExclusiveDaa"], len(rows), occupied=busy)
            final = earliest_paid_final(rows, pub, occupied=busy, replay_ms=replay_ms)
            if final is None or rows[final][2] > daa+width:
                counts["noTimelyFinal"] += 1
            else:
                counts["timingOnly"] += 1
                elapsed.append(rows[final][3] - rows[a][3])
        result = dict(counts, total=sum(counts.values()))
        if timed:
            result["execCloseToFinalMs"] = dict(minimum=min(elapsed, default=None), maximum=max(elapsed, default=None),
                                                within600s=sum(t <= 600000 for t in elapsed))
        return result

    occupied = {i for i, v in enumerate(data["occupied"]) if v}
    report = dict(source=digest(data), gapBlue=gap, finalWidth=width, signed=False,
                scope="Overlapping observed suffixes only. Hypothetical EXEC DAA offsets from service origin. "
                      "No Ready, ROLE, Mass, wall time, draw or award checks. No actual paid claims.",
                cases=[dict(execOffsetDaa=d, empty=project(d, set()), occupied=project(d, occupied))
                       for d in range(panel["releaseFromDaa"]-width, ex["releaseFromDaa"])])
    if timed:
        report.update(minerMs=miner_ms, replayMs=replay_ms,
                      scope="Overlapping actual header timestamps as proxies. Hypothetical EXEC offsets. "
                            "No Ready, ROLE, Mass, network, draw, award or public execution. "
                            "EXEC close to Final is not the interval between inference starts.")
    return report


def smol_final_slots():
    from decimal import Decimal
    from hashlib import sha256
    path = E.parent/"testnet12-smollm2-framed-replay.json"
    raw = path.read_bytes()
    log = (E/"paid-cli-557.json").read_bytes()
    require(sha256(log).hexdigest() == "f8352c56605b0753c535c638ab5414aae82d034e344b361de7d7469f763e85cb",
            "changed retained replay")
    retained = json.loads(log)["additional"][0]
    frame = json.loads(raw, parse_float=Decimal)
    require(sha256(raw).hexdigest() == retained["fixtureSha256"] and frame["recordsMatched"] is True
            and frame["artifactSha256"] == retained["artifactSha256"] and frame["positions"] == retained["positions"] == 98,
            "different SmolLM2 work")
    miner = int(frame["producerSeconds"]*1000)
    replay = int((Decimal(retained["inventoryAndReplay"].removesuffix("s"))*1000).to_integral_value(rounding="ROUND_CEILING"))
    return dict(fixtureSha256=retained["fixtureSha256"], retainedSha256=sha256(log).hexdigest(),
                mac=observed_final_slots(miner_ms=miner, replay_ms=replay),
                sensitivity=observed_final_slots(miner_ms=267188, replay_ms=267188))


def smol_rolling_slots():
    """Repeat scores, occupancy and header intervals together. No calendar reset."""
    data = read(E/"tb1-rc3-room-603.json")
    mac = smol_final_slots()["mac"]
    require(digest(data) == mac["source"], "different rolling history")
    result = dict(source=mac["source"], minerMs=mac["minerMs"], replayMs=mac["replayMs"],
                  scope="Repeated RC3 suffixes, local packets, hypothetical offsets. No Ready, ROLE, draw or award.",
                  cases={})
    shared = {}
    for start in (2, 94):
        cases = result["cases"][str(start)] = {}
        for name, costs in (("order", None), ("mac", (mac["minerMs"], mac["replayMs"]))):
            counts = rolling_closes(data["selectedScores"][start:], late_exec_rounds(), 16, 368,
                                    generations=4, lifecycle=data["occupied"][start+1:], local_packets=True, timing=costs)
            cases[name] = [dict(calendars=len(row), bestOriginCount=max(row.values(), default=0),
                                calendarOriginPairs=sum(row.values())) for row in counts]
            if start == 2:
                shared[name] = [set(row) for row in counts]
            else:
                shared[name] = [len(keys.intersection(row)) for keys, row in zip(shared[name], counts, strict=True)]
    result["commonCalendars"] = shared
    return result
