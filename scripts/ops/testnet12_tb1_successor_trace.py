"""Recheck fixed TB1 trials on the ordinary T12 branch through the next PANEL preparation.

Read-only. Actual selected order and a conditional empty-side deferral replay
are separate. No retrospective origin, signature or generated block is usable.
"""
from bisect import bisect_right
from collections import Counter
from hashlib import sha256
from itertools import pairwise
import json
from pathlib import Path
import struct
import sys

from testnet12_tb1_full_room import (ClockReplay, E, LOADS, OUTCOMES, activation_lead, assess, check_windows,
    digest, edges, load_section, project, read, require, stage_rates, validate_trial, verify_bodies)
from testnet12_tb1_history import distribution, samples
from tb1_common_recovery_request import earliest_paid_final, earliest_publication, original_intake_room


def capture(pages, extension, binary, *, observe=None):
    """Use the previously hashed four-peer prefix. Require matching bodies on every new source."""
    pin = read(E/"tb1-full-room-317.json")
    require(sha256(binary.read_bytes()).hexdigest() == read(E/"tb1-template-cuts-311.json")["nativeSha256"],
            "different native body reader")
    start = read(pages/"2/trace.json")[read(E/"tb1-paid-gaps-316.json")["excludedEarlier"]:]
    first = read(pages/"live/2/trace.json")
    trace = start + first[1:]
    require(start[-1] == first[0] and digest(trace) == pin["postUpdateExtension"]["traceSha256"],
            "different ordinary branch")
    who = read(pages/"2/current/verified.json")
    blocks, raw = load_section(pages/"2/current", who, start)
    older, earlier = load_section(pages/"live/2/extension", who, first)
    require(all(raw[k] == earlier[k] and blocks[k] == older[k] for k in raw.keys() & earlier.keys()),
            "changed prior join")
    blocks.update(older)
    checked = verify_bodies(binary, raw | earlier)
    require(digest(checked) == pin["firstLeadOrigin"]["hash"], "different verified prefix")
    if observe is not None:
        observe(raw | earlier)
    del raw, earlier
    end = read(extension/"end.json")
    source = []
    for i in (0, 1, 3):
        peer = read(pages/"live"/str(i)/"extension/verified.json")
        source.append(dict(who=peer, data=read(extension/str(i)/"trace.json")[::-1]))
    require(len(end) == 3 and {r["snapshot"]["peer"] for r in end} ==
            {sha256(s["who"]["peer"].encode()).hexdigest() for s in source}
            and all(r["point"] == end[0]["point"] and r["unchanged"] is True
                    and r["snapshot"]["block"] == r["point"]["block"] and r["snapshot"]["daa"] == r["point"]["daa"]
                    and r["snapshot"]["authority"] is None and len(r["snapshot"]["models"]) == 7
                    and r["snapshot"]["models"] == end[0]["snapshot"]["models"]
                    and all(not m["miningAuthorized"] and not m["voting"] for m in r["snapshot"]["models"].values())
                    for r in end),
            "different live peers or points")
    suffix = samples(source, end[0]["point"])[::-1]
    require(trace[-1] == suffix[0], "missing overlap")
    for i, src in zip((0, 1, 3), source, strict=True):
        block, raw = load_section(extension/str(i)/"extension", src["who"], suffix)
        if i == 0:
            reference = block, raw
        else:
            require(reference == (block, raw), "different extension bodies")
    extra = verify_bodies(binary, raw)
    join = trace[-1][0]
    require(blocks.keys() & block.keys() == {join} and blocks[join] == block[join]
            and checked[join] == extra[join], "different extension join")
    if observe is not None:
        observe(raw)
    blocks.update(block)
    checked.update(extra)
    trace += suffix[1:]
    for h, score, daa, stamp in trace:
        header = blocks[h]["header"]
        require([score, daa, stamp] == [header["blueScore"], header["daaScore"], header["timestamp"]],
                "wrong selected header values")
    return trace, blocks, checked, dict(addedHeaders=len(suffix)-1, addedBodies=len(extra)-1,
        extensionPeers=3, extensionSha256=digest(suffix), prefixSha256=pin["postUpdateExtension"]["traceSha256"])


def successor_window(trace, merges, clocks, rounds, stride, service, count):
    """Include all 18 first-generation boundaries and a prefix of the next PANEL's five VSS cuts."""
    require(type(count) is int and 0 <= count <= 5 and min(stride, service) > 0, "invalid successor horizon")
    targets = []
    for name, row in rounds.items():
        for i, cut in enumerate(row["vssAndFreezeBlue"]):
            owner = "EXEC" if name == "PANEL" and i < 5 else name
            targets.append((cut, rounds[owner]["releaseFromDaa"]))
    targets.sort()
    require(len(targets) == 18 and service >= max(r["deadlineExclusiveDaa"] for r in rounds.values()),
            "incomplete initial service")
    next_panel = [stride+x for x in rounds["PANEL"]["vssAndFreezeBlue"][:count]]
    targets.extend((cut, service + rounds["EXEC"]["releaseFromDaa"]) for cut in next_panel)
    cuts, limits = zip(*targets, strict=True)
    origins = sum(r[2]+service <= trace[-1][2] and r[1]+cuts[-1] <= trace[-1][1] for r in trace)
    return project(trace, merges, cuts, limits, clocks, origins=origins,
                   plan=(rounds, "full", (stride, service), next_panel))


def paid_margins(trace, start, deferred, rounds, pos, width):
    """Upper bounds in observed header time. Preserve the activation and Final clocks."""
    rows = [(h, b-deferred.get(i-1, 0), d, t) for i, (h, b, d, t) in enumerate(trace) if i >= start]
    ex, panel = rounds["EXEC"], rounds["PANEL"]
    a, p = (pos[r["vssAndFreezeBlue"][-1]]-start for r in (ex, panel))
    base = rows[0][2]
    room = original_intake_room(rows, a, p, base+ex["releaseFromDaa"], base+ex["deadlineExclusiveDaa"])
    pub = earliest_publication(rows, p, base+panel["releaseFromDaa"], base+panel["deadlineExclusiveDaa"], len(rows))
    last = bisect_right([r[2] for r in rows], rows[a][2]+width)-1
    final = earliest_paid_final(rows, pub)
    require(room is not None and final is not None and last >= final and last+1 < len(rows),
            "unconfirmed paid tail")
    return dict(originIndex=start, originalMs=room, approvalMs=rows[last-2][3]-rows[pub+1][3],
                finalDaaSpare=rows[a][2]+width-rows[final][2])


def evaluate(trace, start, deferred, trial, result, rates, width, *, record_slots):
    if len(trial) == 3:
        return assess(trace, start, deferred, trial, result, rates, width, record_slots=record_slots)
    # Keep maximum-load counters local until the successor checks also pass.
    rounds, mode, handover, cuts = trial
    initial = Counter()
    status = assess(trace, start, deferred, (rounds, mode, handover), initial, rates, width, record_slots=True)
    if status != "timingOnly":
        return status
    base, daa = trace[start][1:3]
    service = daa + handover[1]
    pos = {r[1]-base-deferred.get(i-1, 0): i for i, r in enumerate(trace) if i >= start}
    if cuts:
        # A successor cannot repair a skipped cut by pruning the virtual parents
        # of its own activation block. A parent must already carry the new plan.
        if any(trace[i][2] < service and trace[i+1][1]-base > cuts[0] for i in deferred):
            return "beforeSuccessor"
        if trace[pos[cuts[-1]]][2] >= service + rounds["EXEC"]["releaseFromDaa"]:
            return "lateNextPreparation"
    for label, need in LOADS.items():
        if not initial["fits_" + label]:
            continue
        result["initial_" + label] += 1
        if all((pos[y]-pos[x])*rates["PANEL"][j] >= need[j] for j, (x, y) in enumerate(pairwise(cuts))):
            result["fits_" + label] += 1
            if label == "independentMaxima":
                result.setdefault("windows", []).append(paid_margins(trace, start, deferred, rounds, pos, width))
    return "timingOnly"


def summarize(stats):
    require(stats["clockChanged"] + stats["traceUnsupported"] + stats["clockConsistentWithDeferral"]
            == stats["projectedWithDeferral"], "unaccounted deferral")
    for row, expected in [(stats, stats["clockConsistentWithDeferral"]),
                          (stats.get("observedIntake", {}), stats["exactObserved"])]:
        require(sum(row.get(k, 0) for k in (*OUTCOMES, "beforeSuccessor", "lateNextPreparation")) == expected,
                "unaccounted timing")
        row.pop("stageCapacity", None)
        if "windows" in row:
            windows = row["windows"]
            require(len({w["originIndex"] for w in windows}) == len(windows) == row["fits_independentMaxima"],
                    "duplicate origin or missing paid windows")
            row["headroom"] = {k: distribution([w[k] for w in windows])
                               for k in ("originalMs", "approvalMs", "finalDaaSpare")}
    return stats


def review(pages, extension, binary, profile):
    trace, blocks, checked, meta = capture(pages, extension, binary)
    report = replay(pages, binary, profile, trace, blocks, checked, meta)
    return dict(report, ordinary=read(E/"mad2-model-channels-360.json")["ordinary"],
                trackedBalancesUnchanged=True, committeeRegistered=False, miningAuthorized=0)


def replay(pages, binary, profile, trace, blocks, checked, meta, *, verify_clock=None):
    pin = read(E/"tb1-full-room-317.json")
    source = read(pages/"lead.json")
    require(sha256(profile.read_bytes()).hexdigest() == source["profileSha256"] == pin["profileSha256"]
            and source["auditSha256"] == pin["auditSha256"] and source["nativeInputSha256"] == pin["inputSha256"],
            "wrong parameters or preview")
    shared = source["native"]["sharedSeats"]
    merges, clocks = edges(trace, blocks, checked), ClockReplay(trace, blocks, checked)
    trials = {}
    rates = {k: stage_rates(ph) for k, ph in shared["leadPreview"]["phases"].items()}
    width = shared["leadPreview"]["paidLimits"]["finalDaa"]
    for name in ("ready", "dense", "lead"):
        plan = shared[name+"Preview"]
        validate_trial(shared, source["observation"]["point"], mode=name)
        rounds = plan["relativeRounds"]
        require(rounds == pin["trials"][name]["rounds"] and plan["paidLimits"]["finalDaa"] == width
                and rates == {k: stage_rates(ph) for k, ph in plan["phases"].items()}, "changed trial")
        stride, service = struct.unpack_from("<QQ", bytes.fromhex(plan["continuation"]["openingHex"]), 384)
        first = min(r["vssAndFreezeBlue"][0] for r in rounds.values())
        require(first == rounds["PANEL"]["vssAndFreezeBlue"][0], "unexpected successor order")
        trials[name] = dict(lead=activation_lead(trace, stride, service, first),
            throughExpiry=check_windows(trace, merges, clocks, 0, plan, None, "full"),
            throughActivation=[successor_window(trace, merges, clocks, rounds, stride, service, n) for n in range(6)])
    clock = clocks.run(binary, profile, rates, width, record_slots=True, assess=evaluate)
    if verify_clock is not None:
        verify_clock(clocks.cases, clock)
    for trial in trials.values():
        for row in [trial["throughExpiry"], *trial["throughActivation"]]:
            summarize(row)
    return dict(**meta, headers=len(trace), bodies=len(checked), start=trace[0], end=trace[-1],
                network="testnet-12",
                nativeSha256=sha256(binary.read_bytes()).hexdigest(), profileSha256=pin["profileSha256"],
                traceSha256=digest(trace), checkedSha256=digest(checked), clock=clock, trials=trials,
                scope="Ordinary history only. Conditional rejoin under fixed colors, order and timestamps. "
                      "Index 0 covers service start, 1..5 add successive PANEL cuts. No real duties or signatures.",
                adopted=False, signingInput=False)


if __name__ == "__main__":
    print(json.dumps(review(*(Path(p) for p in sys.argv[1:])), indent=2))
