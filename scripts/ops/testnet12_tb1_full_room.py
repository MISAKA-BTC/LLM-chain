"""Recheck T12 capacity with four peers. No signing, submission or synthetic block IDs."""
from bisect import bisect_left
from hashlib import sha256
import json
from pathlib import Path
import struct
import sys

from testnet12_tb1_cut_bodies import ClockReplay, collect, edges, intake, load_section, project, role_room, verify_bodies
from testnet12_tb1_history import distribution, paired_after_cut, replay_clock
from testnet12_tb1_paid_gaps import capacity_limits, extend
from testnet12_tb1_ready_room import E, LOADS, digest, read, require, stage_rates, validate_trial


OUTCOMES = ("lateClose", "panelBeforeExecRelease", "tooFewChildren", "noIntakeRoom", "noJointReady",
            "noPanelPublication", "incompleteTail", "lateFinal", "noBindingRoom", "lateRoleClose",
            "noRolePublication", "noSuccessorCertificate", "unobservedActivation", "lateActivation",
            "noActivationLead", "timingOnly")


def verified_pages(peers, rows, split, root, suffix, pages, binary, pin):
    """Reuse three post-update copies. Compare the restored fourth and pre-update pages."""
    stop = read(E/"linux-start-286.json")["after3"]
    endpoint = read(E/"remote-restart-310.json")["observations"][-1]["point"]
    for i in (0, 1, 3):
        require(read(root/str(i)/"update/verified.json") == peers[i]["who"], "changed body source")
    prefix, blocks, raw = collect(root, endpoint, rows[split][0], stop["block"])
    require(prefix == rows[split:split+len(prefix)], "different post-update headers")
    blocks, raw = extend(root, suffix, rows[split+len(prefix)-1:], blocks, raw)
    require((blocks, raw) == load_section(pages/"2/current", peers[2]["who"], rows[split:]),
            "restored peer disagrees on post-update bodies")
    for i, peer in enumerate(peers):
        earlier = load_section(pages/str(i)/"older", peer["who"], rows[:split+1])
        if i == 0:
            old, old_raw = earlier
        else:
            require((old, old_raw) == earlier, "different pre-update bodies")
    require(all(blocks[k] == old[k] and raw[k] == old_raw[k] for k in old.keys() & blocks.keys()),
            "different deployment boundary")
    verified = verify_bodies(binary, old_raw | raw)
    require(digest({k: verified[k] for k in raw}) == pin["checkedSha256"], "changed post-update verification")
    return old | blocks, verified


def activation_lead(rows, stride, service, first):
    """Necessary Blue headroom at the earliest service child, before modeling any deferral."""
    daa = [r[2] for r in rows]
    require(rows and min(stride, service, first) > 0 and all(x[1] < y[1] for x, y in zip(rows, rows[1:])),
            "invalid activation trace")
    require(all(x <= y <= x+1 for x, y in zip(daa, daa[1:])), "missing DAA step")
    spans = [rows[bisect_left(daa, t+service)][1] - blue for _, blue, t, _ in rows if t+service <= daa[-1]]
    return dict(complete=len(spans), blue=distribution(spans), latestBlue=stride+first-2,
                withinLead=sum(span+2 <= stride+first for span in spans))


def assess(trace, start, deferred, trial, result, rates, width, *, record_slots):
    rounds, mode, handover = trial
    require(mode in ("roleOnly", "paired", "full"), "unknown timing scope")
    if mode != "roleOnly":
        return intake(trace, start, deferred, rounds, result, rates, width, record_slots=record_slots,
                      handover=handover if mode == "full" else None)
    # Independent ROLE timing only. No credit for a missing EXEC or PANEL close.
    rows = [(None, b-deferred.get(j-1, 0), d, t) for j, (_, b, d, t) in enumerate(trace) if j >= start]
    indices = {r[1]-rows[0][1]: i for i, r in enumerate(rows)}
    capacity = {}
    status = role_room(rows, indices, rounds, rates, capacity, handover, role_only=True)
    if status:
        return status
    for name, need in LOADS.items():
        if all(x >= n for x, n in zip(capacity["ROLE"], need, strict=True)):
            result["fits_" + name] += 1
    return "timingOnly"


def check_windows(rows, merges, clocks, split, plan, paired, mode):
    rounds = plan["relativeRounds"]
    stride, service = struct.unpack_from("<QQ", bytes.fromhex(plan["continuation"]["openingHex"]), 384)
    names = {"paired": ("EXEC", "PANEL"), "roleOnly": ("ROLE",), "full": ("EXEC", "PANEL", "ROLE")}[mode]
    deadlines = {}
    for purpose in names:
        for stage, offset in enumerate(rounds[purpose]["vssAndFreezeBlue"]):
            owner = "EXEC" if purpose == "PANEL" and stage < 5 else purpose
            require(offset not in deadlines, "coincident cuts require joint evaluation")
            deadlines[offset] = rounds[owner]["releaseFromDaa"]
    cuts = sorted(deadlines)
    start = split if mode == "paired" else 0
    origins = paired["origins"] if mode == "paired" else replay_clock(plan, rows[::-1])["complete"]
    result = project(rows[start:], merges[start:], cuts, [deadlines[x] for x in cuts], clocks, offset=start,
                     plan=(rounds, mode, (stride, service)), origins=origins)
    if mode == "paired":
        require(result["exactObserved"] == paired["exactTwelve"], "inconsistent observed positions")
    return result


def review(history, root, profile, suffix, pages, report):
    pin = read(E/"tb1-paid-gaps-316.json")
    deployed = read(E/"ordinary-deployed-31560.json")
    source = read(report)
    native, point = source["native"], source["observation"]["point"]
    baseline = read(E/"template-pruning-315.json")["paid135M"]
    binary = root/"verify"
    require(point == baseline["observation"]["point"] and source["nativeInputSha256"] == baseline["inputSha256"]
            and native["parent"] == point["block"] and native["copies"] == 4
            and len(source["rejectedViews"]) == 19 and len(source["rejectedNative"]) == 9
            and source["profileSha256"] == sha256(profile.read_bytes()).hexdigest()
            and sha256(binary.read_bytes()).hexdigest() == read(E/"tb1-template-cuts-311.json")["nativeSha256"],
            "wrong native inputs or checks")
    shared = native["sharedSeats"]
    plans, results = {}, {}
    for name in ("ready", "dense", "lead"):
        continuation = validate_trial(shared, point, mode=name)
        plan = plans[name] = shared[name+"Preview"]
        results[name] = dict(rounds=plan["relativeRounds"], general=continuation["projectedReplayCalendar"])
        if "validatedBodies" in continuation:
            projection = continuation["validatedBodies"]
            results[name]["selected"] = {k: projection[k] for k in (
                "jointReadyReservation", "roleReadyReplay", "rolePublicationReplay", "projectedReplayCalendar")}
    peers = [read(history/f"four-time{i}.json.gz") for i in range(4)]
    paired = paired_after_cut(peers, point, deployed, plans)
    rows = peers[0]["data"][::-1]
    split = paired["excludedEarlier"]
    require(digest(rows[::-1]) == pin["fullTraceSha256"] and paired["traceSha256"] == pin["traceSha256"],
            "changed four-peer trace")
    blocks, checked = verified_pages(peers, rows, split, root, suffix, pages, binary, pin)
    merges, clocks = edges(rows, blocks, checked), ClockReplay(rows, blocks, checked)
    require(plans["ready"]["relativeRounds"] == read(E/"tb1-template-cuts-311.json")["ready"],
            "changed Ready baseline")
    rates = {p: stage_rates(phases) for p, phases in plans["ready"]["phases"].items()}
    for name, plan in plans.items():
        trial = results[name]
        stride, service = struct.unpack_from("<QQ", bytes.fromhex(plan["continuation"]["openingHex"]), 384)
        first = min(r["vssAndFreezeBlue"][0] for r in trial["rounds"].values())
        trial["activation"] = activation_lead(rows, stride, service, first)
        for mode in ("paired", "roleOnly", "full"):
            trial[mode] = check_windows(rows, merges, clocks, split, plan, paired["trials"][name], mode)
    clock = clocks.run(binary, profile, rates, plans["ready"]["paidLimits"]["finalDaa"], record_slots=True, assess=assess)
    for trial in results.values():
        for mode in ("paired", "roleOnly", "full"):
            stats = trial[mode]
            require(stats["clockChanged"] + stats["traceUnsupported"] + stats["clockConsistentWithDeferral"]
                    == stats["projectedWithDeferral"], "unaccounted deferrals")
            require(stats["exactObserved"] == sum(stats.get("observedIntake", {}).get(key, 0)
                    for key in OUTCOMES) and stats["clockConsistentWithDeferral"] == sum(stats[k] for k in OUTCOMES),
                    "unclassified replay outcome")
            slots = stats.pop("stageCapacity", [])
            require(mode == "roleOnly" or len(slots) == stats["timingOnly"], "missing per-stage capacity")
            if "observedIntake" in stats:
                stats["observedIntake"].pop("stageCapacity", None)
            if mode == "paired" and slots:
                trial["pairedCapacity"] = capacity_limits(slots)
    return dict(peers=4, headers=len(rows), bodies=len(checked), fullTraceSha256=pin["fullTraceSha256"],
                checkedSha256=digest(checked), auditSha256=source["auditSha256"], inputSha256=source["nativeInputSha256"],
                profileSha256=source["profileSha256"], nativeBounds=shared["selectedBodyBounds"], clock=clock,
                pairedAfter=deployed["afterBlock"], pairedHeaders=len(rows)-split, trials=results,
                scope="Paired uses post-update rows only. Full, activation and ROLE-only include earlier rows. "
                      "Fixed order, colors and DAA. Otherwise empty slots. No propagation, custody or funding proof.",
                realDuties=False, signingInput=False, adopted=False)


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), indent=2))
