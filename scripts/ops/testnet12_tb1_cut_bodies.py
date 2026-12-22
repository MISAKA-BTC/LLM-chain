"""Check three post-update RPC body captures and project optional local TB1 cut preservation.

This is not a DAG or DAA simulation. Selected order, colors and the DAA
trace are held fixed. A deferred side Blue must reappear in the backlog.
A positive count is only a sensitivity result. The projected histories
are never passed to a signer. No substituted hash is a valid new header.
"""
from collections import Counter
from hashlib import sha256
from itertools import pairwise
import json
from pathlib import Path
import subprocess
import sys

from tb1_common_recovery_request import earliest_paid_final, earliest_publication, handover_offsets, original_intake_room
from testnet12_tb1_rolling_review import validate_trial
from testnet12_tb1_ready_room import LOADS, stage_rates
from testnet12_blue_merges import E, ROOT, classify, page_data, read
from testnet12_registrant_observation import digest
from testnet12_tb1_history import samples, require


def load_section(folder, identity, trace):
    blocks = page_data(folder, identity, trace)
    body = {}
    cursor = 0
    while cursor < len(trace)-1:
        page = read(folder / f"p{cursor:04d}.json.gz")["page"]
        prev = cursor
        for raw in page["blocks"]:
            k = raw["header"]["hash"]
            require(k in blocks and raw["header"] == blocks[k]["header"], "different body source")
            # Ignore mutable child/status metadata, never transactions, EVM
            # payload, transaction order or the header commitments.
            txs = [dict(tx, verboseData=None) for tx in raw["transactions"]]
            row = dict(header=raw["header"], transactions=txs, evmPayload=raw["evmPayload"],
                       verboseData=dict(raw["verboseData"], childrenHashes=[]))
            require(body.setdefault(k, row) == row, "conflicting overlapping body")
            if cursor+1 < len(trace) and k == trace[cursor+1][0]:
                cursor += 1
            if k == trace[-1][0]:
                break
        require(cursor > prev, "incomplete body page")
    return blocks, body


def collect(root, endpoint, origin, stop):
    captures = []
    for node in ("0", "1", "3"):
        folder = root/node
        trace = read(folder/"trace.json")
        identity = read(folder/"update/verified.json")
        require(trace[0][0] == origin and trace[-1][0] == endpoint["block"], "wrong interval")
        split = next(i for i, row in enumerate(trace) if row[0] == stop)
        a, ar = load_section(folder/"update", identity, trace[:split+1])
        b, br = load_section(folder/"stop", identity, trace[split:])
        require(all(a[k] == b[k] and ar[k] == br[k] for k in a.keys() & b.keys()), "changed section boundary")
        captures.append(dict(who=identity, data=trace[::-1]))
        if node == "0":
            reference = a | b, ar | br
        else:
            require(reference == (a | b, ar | br), "peer body, header or merge-set disagreement")
    return samples(captures, endpoint)[::-1], *reference


def verify_bodies(binary, bodies):
    data = b"".join(json.dumps(bodies[k], separators=(",", ":")).encode()+b"\n" for k in sorted(bodies))
    raw = subprocess.check_output([str(binary)], input=data)
    rows = [json.loads(line) for line in raw.splitlines()]
    require([r["hash"] for r in rows] == sorted(bodies), "wrong native output coverage")
    return {r["hash"]: r for r in rows}


def edges(trace, blocks, checked):
    result = []
    for parent, child in pairwise(trace):
        block = blocks[child[0]]
        blues, reds = block["mergeSetBluesHashes"], block["mergeSetRedsHashes"]
        require(blues and blues[0] == parent[0] == block["selectedParentHash"] and len(blues) == child[1]-parent[1]
                and checked[parent[0]]["heartbeat"], "not a heartbeat selected path")
        side = blues[1:]+reds
        require(len(set(blues + reds)) == len(blues) + len(reds) and all(k in checked for k in side),
                "duplicate or unchecked side block")
        allowed = (len(block["header"]["parentsByLevel"][0]) > 1 and bool(side)
                   and all(checked[k]["eligible"] for k in side))
        result.append((len(blues)-1, allowed, not side))
    return result


def intake(trace, start, deferred, plan, result, rates, final_width, *, record_slots=False, handover=None,
           generation=0, parent_carriage=True, occupied=(), local_packets=False, edges=None, role_result_lag=0,
           incoming_release=None, fresh_registration=False):
    """Test EXEC publication and Original intake at exact projected closes."""
    rows = [(None, blue - deferred.get(i - 1, 0), daa, stamp)
            for i, (_, blue, daa, stamp) in enumerate(trace) if i >= start]
    by_score = {row[1] - rows[0][1]: i for i, row in enumerate(rows)}
    ex, panel = plan["EXEC"], plan["PANEL"]
    a, p = (by_score[x["vssAndFreezeBlue"][5]] for x in (ex, panel))
    require(0 < a < p, "missing paired closes")
    base = rows[0][2]
    release = base + ex["releaseFromDaa"]
    if rows[a][2] >= release or rows[p][2] >= base + panel["releaseFromDaa"]:
        return "lateClose"
    if rows[p][2] < release:
        return "panelBeforeExecRelease"
    if p - a < 9:
        return "tooFewChildren"
    if local_packets and a in occupied:
        return "occupiedExecClose"
    # The fresh provider must see the Original in the state committed by
    # the parent of PANEL. The parent cannot also carry that Original.
    if fresh_registration and p in occupied:
        return "occupiedPanelClose"
    room = original_intake_room(rows, a, p - int(fresh_registration), release, base + ex["deadlineExclusiveDaa"],
                                occupied=occupied, local_packets=local_packets)
    if room is None:
        return "noIntakeRoom"
    if edges is not None:
        edges["intakeRoom"] = room
    ready = max(by_score[x["vssAndFreezeBlue"][4]] for x in (ex, panel))
    # A fresh client must observe the selected child of Joint Ready before
    # registering in the close. Even a two-Blue jump counts as just one edge.
    if not any(i not in occupied and rows[i][2] < release for i in range(ready + 1, a - int(fresh_registration))):
        return "noJointReady"
    pub = earliest_publication(rows, p, base + panel["releaseFromDaa"], base + panel["deadlineExclusiveDaa"], len(rows), occupied=occupied)
    if pub is None and rows[-1][2] >= base + panel["deadlineExclusiveDaa"]:
        return "noPanelPublication"
    final = earliest_paid_final(rows, pub, occupied=occupied if local_packets else ())
    if final is None or (fresh_registration and final + 1 >= len(rows)):
        # DAA can stay flat at the inclusive limit, but never move backwards.
        if rows[-1][2] > rows[a][2] + final_width:
            return "lateFinal"
        return "incompleteTail"
    if rows[final][2] > rows[a][2] + final_width:
        return "lateFinal"
    # Necessary record limits only. No inference about signatures,
    # available seats or actual block space under concurrent load.
    capacity = {}
    for name, row in (("EXEC", ex), ("PANEL", panel)):
        cuts = row["vssAndFreezeBlue"][:5]
        capacity[name] = [(by_score[b] - by_score[a]) * rate
                          for (a, b), rate in zip(pairwise(cuts), rates[name], strict=True)]
    if handover is not None:
        status = role_room(rows, by_score, plan, rates, capacity, handover, generation=generation,
                           parent_carriage=parent_carriage, occupied=occupied, edges=edges, role_result_lag=role_result_lag,
                           incoming_release=incoming_release)
        if status:
            return status
    slots = [min(values) for values in zip(*capacity.values(), strict=True)]
    if record_slots:
        result.setdefault("stageCapacity", []).append(capacity)
    for label, need in LOADS.items():
        if all(n >= m for n, m in zip(slots, need, strict=True)):
            result["fits_" + label] += 1
    return "timingOnly"


def activation_window(plan, service, generation, incoming_release=None):
    """Return [start, end) relative to the original recovery, for this fixed-stride preview."""
    # Current rounds already include the generation offset. Only the service
    # boundary uses the original origin. G1 can commit a distinct incoming
    # release, also measured from that origin. Legacy fixed-stride calls omit it.
    start = max((generation + 1) * service, *(r["deadlineExclusiveDaa"] for r in plan.values()))
    end = incoming_release if incoming_release is not None else service + min(r["releaseFromDaa"] for r in plan.values())
    return start, end


def role_publication(rows, close, release, expiry, occupied, lag):
    """Extra selected blocks between short freeze and ROLE result, never a new deadline."""
    require(type(lag) is int and lag >= 0, "invalid ROLE publication lag")
    earliest = earliest_publication(rows, close, release, expiry, len(rows), occupied=occupied)
    if earliest is None:
        return None
    result = earliest + lag
    return result if result < len(rows) and rows[result][2] < expiry else None


def role_room(rows, by_score, plan, rates, capacity, handover, *, role_only=False, generation=0,
              parent_carriage=True, occupied=(), edges=None, role_result_lag=0, incoming_release=None):
    """Necessary selected edges through the first successor. All indices share one origin."""
    first = min(r["vssAndFreezeBlue"][0] for r in plan.values())
    if not role_only and generation == 0:
        # Index zero is the proposed recovery itself. As in initial(), its
        # selected child exposes the assignment before four CLI bindings.
        if 0 in occupied:
            return "occupiedRecovery"
        if sum(i not in occupied for i in range(2, by_score[first])) < 4:
            return "noBindingRoom"
    role = plan["ROLE"]
    cuts = role["vssAndFreezeBlue"]
    close = by_score[cuts[-1]]
    base = rows[0][2]
    release, expiry = (base + role[k] for k in ("releaseFromDaa", "deadlineExclusiveDaa"))
    if rows[close][2] >= release:
        return "lateRoleClose"
    pub = role_publication(rows, close, release, expiry, occupied, role_result_lag)
    if pub is None:
        return "noRolePublication"
    # Four fresh successor bindings followed by the predecessor certificate.
    certificate, activation = handover_offsets(parent_carriage=parent_carriage)
    # One free lifecycle slot per binding and one for the certificate.
    # Advance both offsets together so CLI observation still follows HCR.
    delay = 0
    for slot in range(pub + certificate - 4, pub + certificate + 1):
        while slot + delay < len(rows) and slot + delay in occupied:
            delay += 1
        if slot + delay >= len(rows) or rows[slot + delay][2] >= expiry:
            return "noSuccessorCertificate"
    capacity["ROLE"] = [(by_score[b] - by_score[a]) * rate
                        for (a, b), rate in zip(pairwise(cuts[:5]), rates["ROLE"], strict=True)]
    # Handover::open: old duties must have expired and the successor's
    # service must have started. A later child cannot restore lost Blue lead.
    stride, service = handover
    start, end = activation_window(plan, service, generation, incoming_release)
    active = next((rows[i] for i in range(pub + activation + delay, len(rows))
                   if i not in occupied and rows[i][2] >= base + start), None)
    if active is None:
        return "unobservedActivation"
    if active[2] >= base + end:
        return "lateActivation"
    if active[1] - rows[0][1] + 2 > stride + first:
        return "noActivationLead"
    if edges is not None:
        def relative(row):
            return row[1]-rows[0][1], row[2]-base
        edges.update(certificate=relative(rows[pub+certificate+delay]), activation=relative(active))
    return None


class ClockReplay:
    """Check cursor and grants under fixed colors, side headers and timestamps.

    Retain all captured members at the parent DAA. The first DAA may lack
    predecessors, so never count its steps as a successful clock replay.
    Each projection reuses the observed prefix before its first deferral.
    """
    def __init__(self, trace, blocks, checked):
        self.trace = trace
        self.cases = {}
        self.groups = []
        self.unchanged = []
        self.sides = []
        self.prefix = []
        self.beats = {k for k, v in checked.items() if v["heartbeat"]}
        history = []
        for parent, child in pairwise(trace):
            b = blocks[child[0]]
            keys = b["mergeSetBluesHashes"][1:] + b["mergeSetRedsHashes"]
            headers = [(k, blocks[k]["header"]) for k in keys]
            side = [(k, h["blueScore"], h["daaScore"], h["timestamp"]) for k, h in headers]
            self.sides.append(side)
            history = [h for h in history if h[2] >= parent[2]]
            self.prefix.append(history)
            history = history + [tuple(parent)] + side
        self.baseline = self.path(0, len(self.sides), {})

    def case(self, history, parent, side):
        merged = [parent] + side
        window = tuple(h for h in history + merged if h[2] == parent[2])
        beats = tuple(h[3] for h in merged if h[0] in self.beats)
        attempts = tuple(h[3] for h in merged if h[0] not in self.beats)
        key = (parent[2], window, beats, attempts)
        return self.cases.setdefault(key, len(self.cases))

    def path(self, start, end, deferred):
        history = self.prefix[start]
        pending = []
        lost = 0
        steps = []
        for j in range(start, end):
            k, score, daa, stamp = self.trace[j]
            parent = (k, score - lost, daa, stamp)
            history = [h for h in history if h[2] >= daa]
            side = pending + self.sides[j]
            full = self.case(history, parent, side)
            if j in deferred:
                pending, side = side, []
                lost = deferred[j]
            else:
                pending, lost = [], 0
            chosen = self.case(history, parent, side) if pending else full
            steps.append((j, full, chosen))
            history = history + [parent] + side
        require(not pending, "unmerged projected suffix")
        return steps

    def check(self, result, start, deferred, plan):
        if deferred:
            # Check the remaining observed suffix too. A moved step might
            # still be the reference even after every side block rejoined.
            self.groups.append((result, self.path(min(deferred), len(self.sides), deferred), start, deferred, plan))
        elif plan is not None:
            self.unchanged.append((result, start, plan))

    def run(self, binary, profile, rates, final_width, *, record_slots=False, assess=intake):
        require(sha256(profile.read_bytes()).hexdigest() == "39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9",
                "wrong public parameters")
        data = b"".join(json.dumps(k).encode() + b"\n" for k in self.cases)
        lines = subprocess.check_output([str(binary), str(profile)], input=data).splitlines()
        answers = [json.loads(line) for line in lines]
        require(len(answers) == len(self.cases), "missing native clock answers")
        score = self.trace[0][2]

        def matches(j, case):
            cursor, grant, _ = answers[case]
            child, parent = self.trace[j + 1], self.trace[j]
            return parent[2] != score and child[2] - parent[2] == int(grant) and child[3] >= cursor

        usable = [(j, full) for j, full, _ in self.baseline if self.trace[j][2] != score]
        require(usable and all(matches(j, full) for j, full in usable), "observed DAA or stamp disagrees with replay")
        for result, start, plan in self.unchanged:
            bucket = result.setdefault("observedIntake", Counter())
            bucket[assess(self.trace, start, {}, plan, bucket, rates, final_width, record_slots=record_slots)] += 1
        for result, steps, start, deferred, plan in self.groups:
            for j, full, chosen in steps:
                if answers[full] != answers[chosen]:
                    result["clockChanged"] += 1
                    break
                if not matches(j, chosen):
                    result["traceUnsupported"] += 1
                    break
            else:
                result["clockConsistentWithDeferral"] += 1
                if plan is not None:
                    result[assess(self.trace, start, deferred, plan, result, rates, final_width,
                                  record_slots=record_slots)] += 1
        return dict(historicalMatches=len(usable), excludedFirstScore=len(self.baseline) - len(usable),
                    distinctInputs=len(answers), attemptTicks=sorted({a[2] for a in answers}),
                    assumesAllRecentMembersInWindow=True, answersSha256=digest(answers))


def project(trace, merges, cuts, release, clocks=None, offset=0, plan=None, *, origins=None):
    """An optimistic extra check alongside the unmodified observed trace.

    No omitted Blue disappears. If the next interval is empty, the previous
    deferred tips alone are again candidates. An ineligible mixed interval
    cannot be deferred. A suffix still carrying debt is counted separately.
    """
    require(len(trace) == len(merges) + 1 and cuts and min(cuts) > 0
            and len(release) == len(cuts) and all(a < b for a, b in pairwise(cuts)), "invalid projection")
    for (parent, child), (extra, eligible, empty) in zip(pairwise(trace), merges, strict=True):
        require(child[1] - parent[1] == extra + 1 and extra >= 0 and child[2] >= parent[2]
                and not (empty and (extra or eligible)), "unexplained Blue or invalid merge")
    require(origins is None or (type(origins) is int and 0 <= origins <= len(trace)), "bad origin count")
    result = Counter()
    for i, (_, start, daa, _) in enumerate(trace[:origins]):
        if start+cuts[-1] > trace[-1][1]:
            break
        result["complete"] += 1
        observed = {row[1]-start for row in trace[i:]}
        if all(c in observed for c in cuts):
            result["exactObserved"] += 1
        blue = carry = index = 0
        deferred = {}
        for j in range(i, len(merges)):
            extra, eligible, empty = merges[j]
            grant = blue+1+extra+carry
            if index < len(cuts) and grant > cuts[index]:
                if trace[j+1][2]-daa >= release[index]:
                    result["releaseReached"] += 1
                    break
                if not (eligible or (carry and empty)):
                    result["mixedOrIneligible"] += 1
                    break
                carry += extra
                deferred[j + offset] = carry
                blue += 1
            else:
                blue, carry = grant, 0
            require(blue+carry == trace[j+1][1]-start, "lost deferred Blue")
            if index < len(cuts) and blue == cuts[index]:
                index += 1
            if index == len(cuts) and not carry:
                result["projectedExact"] += 1
                result["projectedWithDeferral"] += int(bool(deferred))
                if clocks is not None:
                    clocks.check(result, i + offset, deferred, plan)
                break
        else:
            result["suffixPending"] += 1
    require(origins is None or result["complete"] == origins, "requested incomplete origin")
    require(sum(result[k] for k in ("projectedExact","mixedOrIneligible","releaseReached","suffixPending")) == result["complete"],
            "unclassified origin")
    for key in ("complete", "exactObserved", "projectedExact", "projectedWithDeferral",
                "mixedOrIneligible", "releaseReached", "suffixPending", "clockChanged",
                "traceUnsupported", "clockConsistentWithDeferral"):
        result.setdefault(key, 0)
    return result


def check_overlap(trace, history, first_fit_daa):
    require(trace and history and trace[-1][2] < first_fit_daa, "overlap with fitted interval")
    overlap = [r for r in trace if r[1] >= history[-1][1]]
    expected = [r for r in reversed(history) if r[1] <= trace[-1][1]]
    require(len(expected) > 1 and expected == overlap, "different preceding selected chain")


def check_preview(source, binary, pin):
    last = pin["observations"][-1]
    require(source["observation"]["point"]["block"] == last["block"]
            and source["nativeInputSha256"] == last["inputsSha256"]
            and source["auditSha256"] == pin["nativePreviewSha256"]
            and source["profileSha256"] == pin["profileSha256"]
            and sha256(binary.read_bytes()).hexdigest() == pin["nativeSha256"], "unrelated prior comparison")
    for name in ("sampled", "ready"):
        require(source["native"]["sharedSeats"][name + "Preview"]["relativeRounds"] == pin[name],
                "calendar changed after fitting")


def review(root, binary, capture, profile, audit, prior_history=None):
    origin = read(E/"ordinary-deployed-31560.json")["afterBlock"]
    stop = read(E/"linux-start-286.json")["after3"]
    endpoint = read(E/"remote-restart-310.json")["observations"][-1]["point"]
    previous = prior_history is not None
    if previous:
        history = read(prior_history)["data"]
        require(digest(history) == read(E/"tb1-paid-clock-304.json")["traceSha256"], "wrong preceding history")
        origin = read(E/"selected-30835.json")["after"]["checkpoint"]["block"]
        stop = read(E/"preflight-30997.json")["checkpoint"]
        prior_daa = read(E/"ordinary-deployed-31560.json")["origin"]
        block, blue, daa, _ = next(r for r in history if r[2] == prior_daa)
        endpoint = dict(block=block, blue=blue, daa=daa)
    trace, blocks, bodies = collect(root, endpoint, origin, stop["block"])
    if previous:
        check_overlap(trace, history, read(E/"tb1-template-cuts-311.json")["firstDaa"])
    views = read(capture)
    require(digest(views) == read(E/"shared-301.json")["captures"][-1]["rpcSha256"], "wrong key reference")
    facts = {row["bond"]:row for row in views[0]["data"]["facts"]}
    models = {m["classId"]:m for m in read(ROOT/"devnet-seven-1216/registry.json")["classes"]}
    checked = verify_bodies(binary, bodies)
    quarantine = {}
    if previous:
        for key, block in blocks.items():
            h = block["header"]
            if h["palwStateRoot"] != "0"*128:
                continue
            row = checked[key]
            require(row["heartbeat"] and not row["eligible"] and row["count"] == 1
                    and not block["isChainBlock"], "uncommitted block is not an inert red heartbeat")
            quarantine[key] = dict(daa=h["daaScore"], selectedParent=block["selectedParentHash"],
                                   mergedBy=[k for k, *_ in trace[1:] if key in blocks[k]["mergeSetRedsHashes"]])
    proof = classify(blocks, trace, facts, models, stop["blue"], quarantined_red=set(quarantine))
    if previous:
        proof["quarantinedRed"] = quarantine
    merged = edges(trace, blocks, checked)
    clocks = ClockReplay(trace, blocks, checked)
    source = read(audit)
    if previous:
        # The preview was computed later. Only its relative offsets and
        # resource ceilings are reused; no historical authority is inferred.
        check_preview(source, binary, read(E/"tb1-template-cuts-311.json"))
    else:
        require(source["observation"]["point"]["block"] in {h[0] for h in trace}, "unrelated preview parent")
    require(source["profileSha256"] == sha256(profile.read_bytes()).hexdigest()
            and source["native"]["copies"] == 3, "unrelated preview")
    shared = source["native"]["sharedSeats"]
    trial = shared["sampledPreview"]
    continuation = validate_trial(shared, source["observation"]["point"], mode="sampled")
    ready = validate_trial(shared, source["observation"]["point"], mode="ready")
    rates = {k: stage_rates(v) for k, v in trial["phases"].items()}
    require(all(shared[name]["phases"] == trial["phases"] for name in ("paidPreview", "compactPreview", "doubleBluePreview", "readyPreview")),
            "different phase rates")
    trials = dict(ready=shared["readyPreview"]["relativeRounds"], sampled=trial["relativeRounds"], paid=read(E/"tb1-paid-clock-304.json")["results"]["paidPreview"]["rounds"],
                  compact=read(E/"tb1-rolling-308.json")["relativeRounds"],
                  double=read(E/"tb1-close-diagnostics-306.json")["wide"])
    results = {}
    split = next(i for i, row in enumerate(trace) if row[0] == stop["block"])
    sections = (("prior", 0),) if previous else (("update", 0), ("stop", split))
    if previous:
        # The classifier's historical split was the Linux stop. This time
        # the second page range starts at a pre-upgrade checkpoint instead.
        proof["segments"] = {"prior": proof["segments"]["earlier"],
                             "from30997": proof["segments"]["fromStopObservation"]}
        for group in proof["groups"]:
            group["byPeriod"] = {k.replace("fromStopObservation", "from30997").replace("earlier", "prior"): v
                                 for k, v in group["byPeriod"].items()}
    for label, start in sections:
        rows = trace[start:]
        section = merged[start:]
        study = {}
        for name, plan in trials.items():
            group = {}
            for kind, purposes, count in (("panel",["PANEL"],5), ("pair",["EXEC","PANEL"],5),
                                           ("closes", ["EXEC", "PANEL"], 6),
                                           ("triple",["EXEC","PANEL","ROLE"],6)):
                deadlines = {}
                for p in purposes:
                    for i, cut in enumerate(plan[p]["vssAndFreezeBlue"][:count]):
                        d = plan[p]["releaseFromDaa"]
                        if p != "ROLE" and i<5:
                            d = min(d,plan["EXEC"]["releaseFromDaa"])
                        deadlines[cut] = min(d,deadlines.get(cut,d))
                cuts=sorted(deadlines)
                group[kind] = project(rows, section, cuts, [deadlines[x] for x in cuts], clocks, start,
                                      plan if count == 6 else None)
            study[name]=group
        results[label]=dict(edges=len(section),jumps=sum(n>0 for n,_,_ in section),
                            bodyEligible=sum(n > 0 and ok for n, ok, _ in section), trials=study)
    replay = clocks.run(binary, profile, rates, trial["paidLimits"]["finalDaa"])
    for section in results.values():
        for groups in section["trials"].values():
            for case in ("closes", "triple"):
                g = groups[case]
                outcomes = ("lateClose", "panelBeforeExecRelease", "tooFewChildren", "noIntakeRoom",
                            "noJointReady", "noPanelPublication", "incompleteTail", "lateFinal", "timingOnly")
                require(sum(g[k] for k in outcomes) == g["clockConsistentWithDeferral"], "missing paid timeline")
                actual = g.setdefault("observedIntake", Counter())
                require(sum(actual[k] for k in outcomes) == g["exactObserved"]
                        == g["projectedExact"] - g["projectedWithDeferral"], "missing unmodified timeline")
                for label in LOADS:
                    g.setdefault("fits_" + label, 0)
                g.setdefault("timingOnly", 0)
            for g in groups.values():
                require(g["projectedWithDeferral"] == g["clockConsistentWithDeferral"] + g["clockChanged"] + g["traceUnsupported"],
                        "missing projected replay")
    return dict(sampled=trial["relativeRounds"], ready=trials["ready"], readyContinuation=ready,
                continuation=continuation, rates=rates, clockReplay=replay, firstDaa=trace[0][2],
                lastDaa=trace[-1][2], peers=3, traceSha256=digest(trace), bodies=len(checked),
                nativeSha256=sha256(binary.read_bytes()).hexdigest(),checkedSha256=digest(checked),proof=proof,results=results,
                assumesFixedDaaOrderAndColors=True,actualClockChecked=False,actualPlan=False,activated=False)


if __name__ == "__main__":
    print(json.dumps(review(*map(Path, sys.argv[1:])), indent=2))
