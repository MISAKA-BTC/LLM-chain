"""RFC-0014 resident latency on one local observer. Read-only, no admission authority.

Run with PLAN --port PORT --count N > samples.jsonl while requests run, then
PLAN --samples samples.jsonl. PLAN contains run, clockDomain (boot identity),
pin (palw_fleet_pin.identity), rule, leaseVersion (1/2/3), limitsId, startup
(cold/prepared), activity
(normal/low), clock (public/accelerated) and requests. Each request names id,
model, startNs (authorization or first demand), requestedNs and optional readyNs
on that same time.monotonic_ns clock. Bind a dispatched request to its signed
offer, job, lease and sequence. Keep unsent requests with a reason. To start
observation before signing, predeclare observeCycles as [{lease, sequence}, ...]
and bind the signed requests at report time. The run and observed cycle set
must be unchanged. Include admission failures. A snapshot cannot discover
an unsubmitted request. One plan per cohort. See test_t13_resident_latency.py.

For cold V3, begin before G1 start with collectInitialPrefix=true, requests=[]
and no cycles. Once the lease ID is known, pass --continue-prefix PREFIX.jsonl
with a new plan (same run, boot, pin and cohort) naming exactly one of
directStartBlock and initialRecoveryBlock, and the cycles. The new output includes the prefix. Bind requests at report
time. An unobserved parent never supplies an elapsed time.

Acceptance times are first sightings of selected blocks. firstReceiptSampleNs
identifies the later RPC sample that first contained the corresponding receipt.
Sample stamps refer to the selected head read, not RPC completion. Backfilled ancestors
have no invented times. This is RPC observation, not a replay audit. Never infer
expiry, settlement, an award or four-peer agreement from a latency threshold.
"""
import argparse
from collections import Counter
from contextlib import closing
import json
import math
from pathlib import Path
import statistics
import sys
import time

sys.path.append(str(Path(__file__).resolve().parents[1] / "drills"))
from misaka_wrpc_json import WsRpc, WsRpcError
from palw_fleet_pin import identity, selected
from protected_claim_observation import consensus_params_id, hash64, require, unsigned
from t13_order_watch import amount, unique

CYCLE = "minimal-resident-cycle-v1"
CLAIM = "minimal-resident-claim-v1"
# CycleLeaseV1::intake_cut. The wire version of a Minimal Job is always 2,
# and both independent lease versions produce a version-3 CyclePlanV1.
LEAD_MS = {1: 1_200_000, 2: 60_000, 3: 30_000}
COHORT = ("rule", "leaseVersion", "limitsId", "startup", "activity", "clock")
TARGET = {"exec": 60, "panel": 60, "final": 900}
INTERVALS = {"startup": ("start", "ready"), "admission": ("request", "job"),
             "exec": ("job", "exec"), "panel": ("original", "panel"), "final": ("job", "final")}


G1_ORIGINS = {"initialRecoveryBlock": "recovery", "directStartBlock": "directStart"}


def initial_origin(doc):
    fields = [k for k in G1_ORIGINS if k in doc]
    require(len(fields) <= 1, "mixed direct start and recovery")
    return (fields[0], hash64(doc[fields[0]])) if fields else None


def subjects(plan):
    pin = plan["pin"]
    hash64(pin["genesis"])
    for k in ("params", "schedule"):
        consensus_params_id(pin[k])
    unsigned(pin["importEpoch"])
    require(all(isinstance(v, str) and v.strip() for v in
                (pin["peer"], plan["clockDomain"], plan["run"], plan["rule"], plan["limitsId"])),
            "missing run, observer, clock domain, rule or resource limits")
    require(plan["startup"] in ("cold", "prepared") and plan["activity"] in ("normal", "low")
            and plan["clock"] in ("public", "accelerated"), "unknown comparison cohort")
    require(type(plan.get("leaseVersion")) is int and plan["leaseVersion"] in LEAD_MS,
            "an explicit lease version is required")
    if "collectInitialPrefix" in plan:
        require(plan["collectInitialPrefix"] is True and plan["leaseVersion"] == 3 and plan["startup"] == "cold"
                and plan["requests"] == [] and not plan.get("observeCycles")
                and initial_origin(plan) is None, "invalid initial prefix scope")
        return set()
    if initial_origin(plan) is not None:
        require(plan["leaseVersion"] == 3 and plan["startup"] == "cold", "not a cold G1 resident run")
    ids, offers = set(), set()
    keys = {(hash64(row["lease"]), unsigned(row["sequence"])) for row in plan.get("observeCycles", [])}
    require((plan["requests"] or keys) and len(plan["requests"]) <= 4096, "missing request ledger or observation scope")
    for r in plan["requests"]:
        require(isinstance(r["id"], str) and r["id"] and r["id"] not in ids, "repeated request")
        ids.add(r["id"])
        hash64(r["model"])
        require(unsigned(r["startNs"]) <= unsigned(r["requestedNs"]), "request precedes activation")
        if r.get("readyNs") is not None:
            require(unsigned(r["readyNs"]) >= r["startNs"], "readiness precedes activation")
        if r.get("offer") is None:
            require(isinstance(r.get("reason"), str) and r["reason"].strip(), "unbound request has no reason")
            continue
        hash64(r["job"])
        require(hash64(r["offer"]) not in offers, "repeated offer")
        offers.add(r["offer"])
        keys.add((hash64(r["lease"]), unsigned(r["sequence"])))
    require(len(keys) <= 256, "too many simultaneous cycle queries")
    return keys


def capture(rpc, plan, path):
    """Sample the same native cycle and Claim views as observe_successor_four."""
    keys = subjects(plan)
    pin = identity(rpc)
    require(pin == plan["pin"], "foreign observer or import epoch")
    tip = hash64(rpc.call("getBlockDagInfo")["sink"])
    stamp = time.monotonic_ns()
    edges = [selected(rpc, tip)]
    while path and tip not in path and edges[-1]["parent"] not in path:
        require(len(edges) < 256, "no common observation anchor within 256 edges")
        edges.append(selected(rpc, edges[-1]["parent"]))

    def query(kind, suffix):
        reply = rpc.call("getPalwFenceSchedule", dict(view=kind, key=tip + "/" + suffix))
        require(reply["available"] is True and unsigned(reply["nowDaa"]) == edges[0]["daa"], "view unavailable")
        doc = json.loads(reply["viewJson"], object_pairs_hook=unique)
        require(doc["found"] is reply["found"], "inconsistent view presence")
        return doc

    cycles = [dict(lease=lease, sequence=seq, view=query(CYCLE, f"{lease}/{seq}")) for lease, seq in sorted(keys)]
    claims = {}
    for cycle in cycles:
        state = cycle["view"]["state"] or {}
        for slot in (state.get("exec") or {}).get("slots", []):
            if slot["claim"] is not None:
                claim = hash64(slot["claim"])
                require(claim not in claims and len(claims) < 256, "duplicate or excessive Claim queries")
                claims[claim] = query(CLAIM, claim)
    metrics = rpc.call("getMetrics", dict(processMetrics=True, connectionMetrics=False, bandwidthMetrics=True,
                                           consensusMetrics=False, storageMetrics=True, customMetrics=False))
    require(identity(rpc) == pin and rpc.call("getBlockDagInfo")["sink"] == tip, "observer moved during read")
    frame = dict(run=plan["run"], clockDomain=plan["clockDomain"], pin=pin, monotonicNs=stamp,
                 cohort={k: plan[k] for k in COHORT}, edges=edges[::-1], cycles=cycles, claims=claims, metrics=metrics)
    if plan.get("collectInitialPrefix"):
        frame["initialPrefix"] = True
    decode(frame, keys)
    return frame


def stable_sample(rpc, plan, path):
    """Retry only reads that straddled a head change on the pinned peer."""
    for attempt in range(4):
        before = rpc.call("getBlockDagInfo")["sink"]
        try:
            frame = capture(rpc, plan, path)
        except (ValueError, WsRpcError):
            if attempt == 3 or identity(rpc) != plan["pin"] or rpc.call("getBlockDagInfo")["sink"] == before:
                raise
            continue
        frame["retries"] = attempt
        return frame


def extend(path, frame, removed):
    """Update the selected path. Pop any displaced suffix, even on a pure rollback."""
    edges = frame["edges"]
    require(0 < len(edges) <= 256, "invalid selected interval")
    for i, edge in enumerate(edges):
        b = hash64(edge["block"])
        require(b != hash64(edge["parent"]), "self-parent")
        unsigned(edge["blue"])
        unsigned(edge["daa"])
        if b in path:
            require(i == 0 and path[b][0] == edge, "conflicting selected block")
            anchor = b
        else:
            anchor = edge["parent"]
        require(not path or anchor in path, "disconnected history")
        while path and next(reversed(path)) != anchor:
            old, _ = path.popitem()
            removed.append(dict(block=old, atNs=frame["monotonicNs"]))
        if b in path:
            continue
        if path:
            parent = path[anchor][0]
            require(edge["blue"] > parent["blue"] and edge["daa"] >= parent["daa"], "regressing selected scores")
        path[b] = (edge, frame["monotonicNs"] if i + 1 == len(edges) else None)


def contract(cycle, expected):
    lease = cycle["lease"]
    version = lease.get("leaseVersion")
    require(type(version) is int and version == expected and version in LEAD_MS,
            "unknown or mixed native lease versions")
    origin_ref = initial_origin(cycle)
    if origin_ref is not None:
        field, anchor = origin_ref
        require(version == 3 and amount(lease["roleEpoch"]) == 1, "wrong initial resident version or role")
        if field == "directStartBlock":
            require(lease.get("sourceAnchor") == anchor, "lease is not bound to the direct start")
    sequence = amount(cycle["sequence"])
    origin, period = amount(lease["originMs"]), amount(lease["cycleMs"])
    start = amount(cycle["cycleStartMs"])
    require(period == 600_000 and start == origin + sequence * period, "different execution calendar")
    cut = start - LEAD_MS[version]
    require(cut >= 0 and "intakeCutMs" in cycle and amount(cycle["intakeCutMs"]) == cut,
            "intake cut differs from native lease version")
    preparation = cycle["preparation"]
    if preparation is not None:
        require(unsigned(preparation["version"]) == (1 if version == 1 else 3), "wrong cycle plan version")
    for offer in cycle["offers"]:
        at = amount(offer["acceptedClockMs"])
        require(origin <= at < cut and (version == 1 or at >= cut - period), "offer outside half-open intake")
        if version != 1:
            ready = cycle["ready"]
            require(ready is not None and amount(ready["accepted"]["blue"]) < amount(offer["accepted"]["blue"])
                    and amount(ready["accepted"]["daa"]) <= amount(offer["accepted"]["daa"])
                    and amount(ready["accepted"]["clockMs"]) <= at, "independent offer precedes selected Ready")


def decode(frame, keys):
    pin, head = frame["pin"], frame["edges"][-1]
    roots = set()

    def view(d, kind):
        require(d["kind"] == kind and type(d["version"]) is int and d["version"] == 1
                and d["genesis"] == pin["genesis"] and d["consensusParamsId"] == pin["params"]
                and d["consensusScheduleId"] == pin["schedule"] and d["readOnly"] is True
                and amount(d["importEpoch"]) == pin["importEpoch"] and d["selectedBlock"] == head["block"]
                and amount(d["selectedBlue"]) == head["blue"] and amount(d["selectedDaa"]) == head["daa"]
                and d["found"] is (d["state"] is not None), "unbound native view")
        roots.add(hash64(d["nativePostStateRoot"]))
        return d["state"]

    cycles = {}
    for entry in frame["cycles"]:
        key = (hash64(entry["lease"]), unsigned(entry["sequence"]))
        require(key not in cycles, "duplicate cycle")
        body = view(entry["view"], CYCLE)
        if body is not None:
            require((body["lease"]["id"], amount(body["sequence"])) == key and body["offersComplete"] is True,
                    "wrong or incomplete cycle")
            contract(body, frame["cohort"]["leaseVersion"])
        cycles[key] = body
    require(set(cycles) == keys, "cycle query missing or unexpected")
    claims = {hash64(k): view(d, CLAIM) for k, d in frame["claims"].items()}
    for state in claims.values():
        if state is not None:
            require(unsigned(state["lease"]["leaseVersion"]) == frame["cohort"]["leaseVersion"],
                    "Claim changed native lease version")
    require(len(roots) <= 1, "mixed post-state")
    return cycles, claims, next(iter(roots), None)


def receipts(r, cycles, claims, path, initial=None):
    """Resolve only this selected owner, slot, Original and G14 randomness."""
    out = {}

    def mark(stage, point):
        block = hash64(point if isinstance(point, str) else point["block"])
        require(block in path, "receipt outside selected observation path")
        edge = path[block][0]
        if isinstance(point, dict):
            require(all(amount(point[k]) == edge[k] for k in ("blue", "daa")), "receipt score mismatch")
        out[stage] = block

    if r.get("offer") is None:
        return out
    cycle = cycles[r["lease"], r["sequence"]]
    if cycle is None:
        return out
    if initial is not None:
        lease = cycle["lease"]
        require(initial_origin(cycle) == initial and amount(lease["roleEpoch"]) == 1,
                "different initial recovery, direct start or role")
        field, anchor = initial
        mark(G1_ORIGINS[field], anchor)
        mark("leaseAccepted", lease["acceptedBlock"])
        require(path[out["leaseAccepted"]][0]["daa"] == amount(lease["acceptedDaa"]),
                "wrong lease acceptance DAA")
        if cycle["ready"] is not None:
            mark("jointReady", cycle["ready"]["accepted"])
    offers = [o for o in cycle["offers"] if o["id"] == r["offer"]]
    if not offers:
        return out
    require(len(offers) == 1, "duplicate native offer")
    o = offers[0]
    require(o["lease"] == r["lease"] and amount(o["sequence"]) == r["sequence"]
            and o["job"] == r["job"] and o["model"] == r["model"] and o["profile"] == cycle["lease"]["profile"]
            and o["minimalReview"] is True and o["version"] == 2, "wrong Job or profile")
    out["leaseVersion"] = cycle["lease"]["leaseVersion"]
    out["jobWireVersion"] = unsigned(o["version"])
    out["intakeCutMs"] = amount(cycle["intakeCutMs"])
    out["acceptedClockMs"] = amount(o["acceptedClockMs"])
    out["reservation"] = hash64(o["rewardReservation"])
    mark("job", o["accepted"])
    phase = o["phase"]
    if phase["kind"] == "unexecuted":
        mark("unexecuted", phase["block"])
        return out
    if phase["kind"] == "queued":
        return out
    execution, ready = cycle["exec"], cycle["ready"]
    require(phase["kind"] == "exec-bound" and phase["close"] == execution["accepted"]["block"]
            and ready["id"] == execution["ready"] and o["id"] in cycle["queue"]["offers"], "foreign EXEC")
    slots = [s for s in execution["slots"] if s["slot"] == phase["slot"]]
    require(len(slots) == 1 and slots[0]["offer"] == o["id"], "wrong EXEC slot")
    certs = {unsigned(c["purposeIndex"], 1): c for c in cycle["certificates"]}
    require(len(certs) == len(cycle["certificates"]), "duplicate certificate")
    if 0 not in certs:
        require(slots[0]["claim"] is None, "Original without EXEC")
        return out
    cert = certs[0]
    out["execRound"] = hash64(cert["round"])
    require(cert["round"] == execution["round"] == ready["rounds"][0]["round"]
            and cert["freeze"] == execution["freeze"] and cert["close"] == phase["close"]
            and amount(cert["accepted"]["blue"]) > amount(execution["accepted"]["blue"]), "EXEC certificate mismatch")
    mark("exec", cert["accepted"])
    if slots[0]["claim"] is None:
        return out
    claim = out["claim"] = hash64(slots[0]["claim"])
    state = claims.get(claim)
    require(state is not None and state["claim"] == claim and state["offer"] == o
            and state["lease"] == cycle["lease"], "foreign or missing Claim")
    original = state["original"]
    require(original["executionAnchor"] == phase["close"] and original["reservation"] == phase["reservation"]
            and original["execSlot"] == phase["slot"], "Original changed reservation")
    mark("original", original["block"])
    reviews = [v for v in state["reviews"] if v["role"] == "G14"]
    require(len(reviews) <= 1, "duplicate G14")
    rand = reviews[0]["randomness"] if reviews else None
    if rand is None:
        require(state["nativeFinal"] is None, "Final without PANEL")
        return out
    out["panelRound"] = hash64(rand["round"])
    require(rand["role"] == "G14" and rand["candidateSet"] == state["candidateSet"]["id"]
            and rand["certificate"] == rand["accepted"]["block"] and rand["round"] != cert["round"],
            "wrong PANEL randomness")
    if cycle["preparation"]["version"] == 3:
        require(1 in certs and certs[1]["round"] == rand["round"] == ready["rounds"][1]["round"]
                and certs[1]["accepted"]["block"] == rand["certificate"] and certs[1]["freeze"] == rand["commitment"],
                "independent PANEL changed round")
    mark("panel", rand["accepted"])
    final = state["nativeFinal"]
    replay, review = state["dualApproval"], reviews[0]
    if replay is not None:
        require(review["acceptedReplayRowPresent"] is True and replay["work"] == original["work"]
                and review["allocation"]["randomness"] == rand and replay["allocations"][0] == review["allocation"]["id"]
                and replay["operators"][1] == review["selectedReviewer"]["operator"] != original["minerOperator"],
                "wrong G14 approval")
        mark("approval", replay["accepted"])
    if final is not None:
        require(replay is not None and final["claim"] == claim and final["work"] == original["work"],
                "Final lacks original G14 approval")
        mark("final", final["block"])
    return out


def stats(values):
    ordered = sorted(values)
    n = len(ordered)
    return dict(count=n, median=statistics.median(ordered) if n else None,
                p95=ordered[(95*n-1)//100] if n else None, maximum=max(ordered, default=None))


def elapsed(start, end):
    if start is None or end is None:
        return None
    require(end >= start, "backwards observation interval")
    return (end - start) / 1e9


G1_STAGES = (*G1_ORIGINS.values(), "leaseAccepted", "jointReady")


def initial_intervals(initial):
    stage = G1_ORIGINS[initial[0]]
    return {stage+"ToLease": (stage, "leaseAccepted"),
            "leaseToReady": ("leaseAccepted", "jointReady"),
            "readyToJob": ("jointReady", "job"),
            stage+"ToFinal": (stage, "final")}


def result(r, evidence, path, height, end, intervals=INTERVALS):
    times = dict(start=r["startNs"], request=r["requestedNs"], ready=r.get("readyNs"))
    require(all(t is None or t <= end for t in times.values()), "request timestamp after observation")
    blocks = {k: evidence[k] for k in (*G1_STAGES, "job", "exec", "original", "panel", "approval", "final", "unexecuted")
              if k in evidence}
    indices = [height[b] for b in blocks.values()]
    require(indices == sorted(indices), "selected receipt order reversed")
    if "leaseAccepted" in blocks:
        origins = [blocks[k] for k in G1_ORIGINS.values() if k in blocks]
        require(len(origins) == 1 and height[origins[0]] < height[blocks["leaseAccepted"]]
                and ("jointReady" not in blocks or height[blocks["leaseAccepted"]] < height[blocks["jointReady"]]),
                "initial obligations need distinct selected positions")
    times.update({k: path[b][1] for k, b in blocks.items()})
    if times.get("job") is not None and times["ready"] is not None:
        require(times["job"] >= times["ready"], "admission before readiness")
    seconds, progress = {}, {}
    for name, (a, b) in intervals.items():
        seconds[name] = elapsed(times.get(a), times.get(b))
        if a in blocks and b in blocks:
            first, last = blocks[a], blocks[b]
            progress[name] = dict(edges=height[last]-height[first],
                                  **{k: path[last][0][k]-path[first][0][k] for k in ("daa", "blue")})
    if "unexecuted" in evidence:
        status, reason = "expired", "native_exec_window_expired"
    elif "job" not in evidence:
        status, reason = "unaccepted", r.get("reason") or "no_selected_offer"
    elif "final" not in evidence:
        waiting = next(k for k in ("exec", "original", "panel", "final") if k not in evidence)
        status, reason = "incomplete", r.get("reason") or "awaiting_" + waiting
    else:
        status, reason = "final", None
    return dict(request=r["id"], model=r["model"], job=r.get("job"), offer=r.get("offer"), lease=r.get("lease"),
                sequence=r.get("sequence"), receipts=evidence, status=status, reason=reason, observedNs=times,
                seconds=seconds, selectedProgress=progress, absentTipSamples=[k for k in blocks if times[k] is None])


def resource_summary(samples):
    values = {k: [] for k in ("cpuUsage", "residentSetSize", "storageSizeBytes", "p2pBytesRx", "p2pBytesTx")}
    for metrics in samples:
        for group, fields in (("processMetrics", ("cpuUsage", "residentSetSize")),
                              ("bandwidthMetrics", ("p2pBytesRx", "p2pBytesTx")),
                              ("storageMetrics", ("storageSizeBytes",))):
            for field in fields:
                v = (metrics.get(group) or {}).get(field)
                if v is None or field == "storageSizeBytes" and type(v) is int and v == 0:
                    continue
                if field == "cpuUsage":
                    require(type(v) in (int, float) and math.isfinite(v) and v >= 0, "bad CPU observation")
                else:
                    unsigned(v)
                values[field].append(v)
    summary = {k: stats(v) for k, v in values.items()}
    for k in ("p2pBytesRx", "p2pBytesTx"):
        counter = values[k]
        complete = len(counter) == len(samples) >= 2 and all(a <= b for a, b in zip(counter, counter[1:]))
        summary[k]["delta"] = counter[-1]-counter[0] if complete else None
    return summary


def prefix_sample(plan, frame, previous):
    require(initial_origin(plan) is not None and frame["initialPrefix"] is True
            and frame["pin"] == plan["pin"] and frame["run"] == plan["run"]
            and frame["cohort"] == {k: plan[k] for k in COHORT}
            and frame["clockDomain"] == plan["clockDomain"]
            and unsigned(frame["monotonicNs"]) > previous
            and frame["cycles"] == [] and frame["claims"] == {}, "invalid initial prefix")
    return frame["monotonicNs"]


def report(plan, frames):
    return replay(plan, frames)[0]


def replay(plan, frames):
    """Retain the selected path and last validated frame for cross-peer checks."""
    keys = subjects(plan)
    path, removed, withdrawals, last = {}, [], [], {}
    require(plan["requests"], "no request ledger")
    previous = -1
    active = False
    observed_receipts = {r["id"]: {} for r in plan["requests"]}
    largest_gap = None
    initial = initial_origin(plan)
    intervals = {**INTERVALS, **initial_intervals(initial)} if initial else INTERVALS
    samples, roots, retries = [], {}, 0
    for frame in frames:
        samples.append(frame["metrics"])
        retries += unsigned(frame.get("retries", 0))
        now = unsigned(frame["monotonicNs"])
        require(frame["cohort"] == {k: plan[k] for k in COHORT}
                and frame["pin"] == plan["pin"] and frame["run"] == plan["run"]
                and frame["clockDomain"] == plan["clockDomain"] and now > previous,
                "mixed run, observer, boot or nonmonotonic sample")
        if previous >= 0:
            largest_gap = max(largest_gap or 0, now - previous)
        if "initialPrefix" in frame:
            require(not active, "prefix after cycle capture")
            previous = prefix_sample(plan, frame, previous)
            extend(path, frame, removed)
            continue
        active = True
        previous = now
        extend(path, frame, removed)
        cycles, claims, root = decode(frame, keys)
        tip = next(reversed(path))
        require(roots.setdefault(tip, root) == root, "same selected tip changed native post-state")
        seen_claims = set()
        for r in plan["requests"]:
            ident = r["id"]
            row = receipts(r, cycles, claims, path, initial)
            if "claim" in row:
                require(row["claim"] not in seen_claims, "same Claim counted twice")
                seen_claims.add(row["claim"])
            old = last.get(ident, {})
            for k in (*G1_STAGES, "job", "exec", "original", "panel", "approval", "final", "unexecuted"):
                if k in old and old[k] != row.get(k):
                    require(old[k] not in path, "receipt vanished on unchanged history")
                    withdrawals.append(dict(request=ident, stage=k, block=old[k], atNs=now))
                    observed_receipts[ident].pop(k)
                if k in row:
                    observed_receipts[ident].setdefault(k, now)
            for anchor, key in (("job", "reservation"), ("job", "acceptedClockMs"), ("job", "intakeCutMs"),
                                ("exec", "execRound"),
                                ("original", "claim"), ("panel", "panelRound")):
                if anchor in old and old[anchor] in path:
                    require(old[key] == row.get(key), "receipt identity changed without rollback")
            last[ident] = row
    require(active, "no selected observation")
    height = {b: i for i, b in enumerate(path)}
    rows = [result(r, last[r["id"]], path, height, previous, intervals) for r in plan["requests"]]
    for row in rows:
        row["firstReceiptSampleNs"] = observed_receipts[row["request"]]
    metrics = {}
    for name in intervals:
        values = [r["seconds"][name] for r in rows if r["seconds"][name] is not None]
        metrics[name] = dict(stats(values), missing=len(rows)-len(values))
        if name in TARGET:
            metrics[name].update(targetUpperSeconds=TARGET[name], aboveUpper=sum(v > TARGET[name] for v in values))
    return dict(run=plan["run"], pin=plan["pin"], clockDomain=plan["clockDomain"],
                cohort={k: plan[k] for k in COHORT},
                requests=len(rows), counts={s: sum(r["status"] == s for r in rows)
                                            for s in ("unaccepted", "incomplete", "expired", "final")},
                reasons=dict(Counter(r["reason"] for r in rows if r["reason"])), seconds=metrics, rows=rows,
                resources=resource_summary(samples), samples=len(samples), through=next(reversed(path)),
                removed=removed, withdrawals=withdrawals, retries=retries, maximumSampleGapNs=largest_gap,
                populationSource="request_ledger",
                fourPeerAgreement=None, naturalAward=None, rewardMaturity=None, settlement=None), path, frame


def compare(baseline, candidate):
    """Keep separate distributions. Never pool successes across runs."""
    require(baseline["run"] != candidate["run"] and baseline["cohort"]["rule"] != candidate["cohort"]["rule"]
            and baseline["cohort"]["leaseVersion"] != candidate["cohort"]["leaseVersion"],
            "comparison needs distinct runs and rules")
    for key in ("limitsId", "clock", "startup", "activity"):
        require(baseline["cohort"][key] == candidate["cohort"][key], f"comparison mismatch: {key}")
    require(Counter(row["model"] for row in baseline["rows"]) == Counter(row["model"] for row in candidate["rows"]),
            "comparison workload differs")
    return dict(baseline=baseline, candidate=candidate)


def load(plan, path):
    with path.open() as stream:
        return report(plan, (json.loads(line, object_pairs_hook=unique) for line in stream))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("plan", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--port", type=int, help="capture local read-only JSONL snapshots")
    mode.add_argument("--samples", type=Path, help="report a single observer JSONL run")
    parser.add_argument("--baseline", type=Path, nargs=2, metavar=("PLAN", "SAMPLES"))
    parser.add_argument("--count", type=int, default=1)
    parser.add_argument("--interval", type=float, default=0.5)
    parser.add_argument("--continue-prefix", type=Path, help="include earlier cold G1 selected-tip samples")
    args = parser.parse_args()
    require(not args.continue_prefix or args.port, "prefix is only for live capture")
    plan = json.loads(args.plan.read_bytes(), object_pairs_hook=unique)
    if args.samples:
        outcome = load(plan, args.samples)
        if args.baseline:
            original, source = args.baseline
            outcome = compare(load(json.loads(original.read_bytes(), object_pairs_hook=unique), source), outcome)
        print(json.dumps(outcome, sort_keys=True, allow_nan=False))
        return
    require(not args.baseline, "baseline is only for reporting")
    require(0 < args.port < 65536 and 0 < args.count <= 100000 and 0 < args.interval <= 60, "invalid capture bounds")
    path = {}
    if args.continue_prefix:
        subjects(plan)
        previous = -1
        with args.continue_prefix.open() as stream:
            for line in stream:
                frame = json.loads(line, object_pairs_hook=unique)
                previous = prefix_sample(plan, frame, previous)
                extend(path, frame, [])
                print(json.dumps(frame, allow_nan=False), flush=True)
        require(path and previous < time.monotonic_ns(), "empty or future prefix")
    with closing(WsRpc(port=args.port)) as rpc:
        for i in range(args.count):
            if i:
                time.sleep(args.interval)
            frame = stable_sample(rpc, plan, path)
            extend(path, frame, [])
            print(json.dumps(frame, allow_nan=False), flush=True)


if __name__ == "__main__":
    main()
