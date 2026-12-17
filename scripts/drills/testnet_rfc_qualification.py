#!/usr/bin/env python3
"""Collect public Testnet observations and check a reviewed qualification dossier.

See scripts/drills/testnet_rfc_qualification.md for the profile and receipt contract.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[2]
CONTROLLER = ROOT / "scripts/drills/isolated-resident-controller"
HORIZONS = (24, 168)


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def file_digest(path):
    state = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            state.update(chunk)
    return state.hexdigest()


def pairs(items):
    result = {}
    for key, value in items:
        require(key not in result, "duplicate JSON key " + key)
        result[key] = value
    return result


def read(path):
    return json.loads(path.read_bytes(), object_pairs_hook=pairs)


def validate_digest(value):
    require(isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value), "expected SHA-256")
    return value


def pin(base, ref):
    relative = Path(ref["path"])
    require(not relative.is_absolute() and ".." not in relative.parts, "relative evidence path required")
    path = (base / relative).resolve()
    require(base.resolve() in path.parents, "evidence escaped dossier")
    require(file_digest(path) == validate_digest(ref["sha256"]), "evidence changed: " + str(relative))
    require(path.is_file() and path.stat().st_size > 0, "empty evidence file")
    return path


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    result = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(result)
    return result


def number(value):
    require(type(value) in (int, str) and re.fullmatch(r"0|[1-9][0-9]*", str(value)), "invalid native counter")
    return int(value)


def valid_id(value, digits):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{" + str(digits) + "}", value) and int(value, 16) > 0


def profile(path, expected):
    raw = path.read_bytes()
    require(digest(raw) == validate_digest(expected), "profile differs from reviewed pin")
    cfg = json.loads(raw, object_pairs_hook=pairs)
    require(cfg["schema"] == "misaka-testnet-qualification-v1", "wrong Testnet qualification profile")
    require(cfg["network"]["name"] == "testnet-12", "public testnet-12 required")
    require(re.fullmatch(r"[0-9a-f]{40}", cfg["source"]["fullCommit"]), "full commit required")
    validate_digest(cfg["source"]["wrpcClientSha256"])
    validate_digest(cfg["candidateNodeSha256"])
    require(Path(cfg["source"]["path"]).resolve() == ROOT, "run this tool from the pinned source")
    require(isinstance(cfg["runId"], str) and cfg["runId"].strip(), "run identity required")
    require(type(cfg["sampleSeconds"]) is int and 1 <= cfg["sampleSeconds"] <= 600, "invalid observation cadence")
    for name, width in (("genesis", 128), ("params", 64), ("schedule", 64), ("minimalActivation", 128),
                        ("publicP2Activation", 128)):
        require(valid_id(cfg["network"][name], width), "invalid network identity " + name)
    nodes = cfg["nodes"]
    require(len(nodes) == 4 and all(len({n[k] for n in nodes}) == 4 for k in ("name", "p2pId")),
            "four distinct native peers required")
    require(len({(n["host"], n["port"]) for n in nodes}) == 4, "reused RPC endpoint")
    for n in nodes:
        require(all(isinstance(n[k], str) and n[k].strip() for k in ("host", "name", "serverVersion", "p2pId"))
                and type(n["port"]) is int and 0 < n["port"] < 65536, "invalid endpoint or peer binding")
    return cfg


def public_migration(cfg, rpc):
    network = cfg["network"]
    for client, native in zip(rpc.clients, rpc.states, strict=True):
        reply = rpc.call(client, "getPalwFenceSchedule", {"view": "gc2-profile-v1", "key": ""})
        require(reply.get("available") is True and reply.get("found") is True, "public P2 profile unavailable")
        profile = json.loads(reply["viewJson"], object_pairs_hook=pairs)
        p2 = profile["publicActivation"]
        minimal = profile["publicMinimalActivation"]
        require(profile["genesis"] == p2["genesis"] == network["genesis"]
                and p2["version"] == 2 and p2["activationId"] == network["publicP2Activation"]
                and minimal["priorPublicActivationId"] == p2["activationId"],
                "public Minimal predecessor differs from the reviewed P2 V2")
        require(minimal["activationId"] == native["nativeMinimalActivation"] == network["minimalActivation"]
                and native["configuredMinimalActivation"] == minimal["activationId"]
                and int(native["selectedDaa"]) >= int(minimal["activationDaa"]),
                "public Minimal descriptor has not been adopted at the selected point")


def sample(cfg, observer, client):
    with observer.RpcRound(cfg, client) as rpc:
        public_migration(cfg, rpc)
        views = rpc.states
        rpc.finish()
        rows = []
        for node, view in zip(cfg["nodes"], views):
            observer.need(view["found"] and view["state"]["activeLeasesComplete"] is True, "incomplete resident state")
            role = observer.role_identity(view["state"]["currentRole"])
            leases = [observer.lease_identity(l)["id"] for l in view["state"]["activeLeases"]]
            observer.need(leases, "no active resident lease")
            rows.append(dict(node=node["name"], peer=node["p2pId"], block=view["selectedBlock"],
                             root=view["nativePostStateRoot"], blue=view["selectedBlue"], daa=view["selectedDaa"],
                             role=role["assignment"], epoch=role["epoch"], leases=leases,
                             nativeMs=view["rateClockAbsoluteMs"]))
        return rows


def connection(cfg):
    observer = module("testnet_native_observer", CONTROLLER / "acceptance/observe_successor_four.py")
    cfg["bounds"] = dict(timeoutSeconds=5, maxFrameBytes=1 << 20, maxRoundCalls=128, retries=2)
    return observer, observer.client_class(cfg)


def collect(args, cfg):
    observer, client = connection(cfg)
    start = time.monotonic_ns()
    deadline = start + (args.hours * 3600 + cfg["sampleSeconds"]) * 10**9
    interval = cfg["sampleSeconds"] * 10**9
    slot = 0
    with args.output.open("x", encoding="utf-8") as output:
        while True:
            target = min(start + slot * interval, deadline)
            time.sleep(max(0, (target - time.monotonic_ns()) / 10**9))
            began = time.monotonic_ns()
            row = dict(schema="misaka-testnet-sample-v1", run=cfg["runId"], profile=args.profile_sha256,
                       utc=datetime.now(timezone.utc).isoformat(), monotonicNs=began, scheduledNs=target, slot=slot, hours=args.hours)
            try:
                row["nodes"] = sample(cfg, observer, client)
            except (OSError, ValueError, KeyError, TypeError, observer.Unobserved, observer.Refusal) as e:
                row["error"] = str(e)[:1024]
            row["elapsedNs"] = time.monotonic_ns() - began
            output.write(json.dumps(row, separators=(",", ":")) + "\n")
            output.flush()
            os.fsync(output.fileno())
            if began >= deadline:
                break
            slot = max(slot + 1, (time.monotonic_ns() - start) // interval + 1)


def claim_snapshot(args, cfg):
    """Read identical accepted Claim receipts from the four moving selected branches."""
    observer, client = connection(cfg)
    claim = observer.hash64(args.claim)
    with observer.RpcRound(cfg, client) as rpc:
        public_migration(cfg, rpc)
        views = rpc.claim(claim)
        for view in views:
            observer.need(view["found"] and view["state"]["claim"] == claim, "Claim unavailable at checked tip")
        fields = ("claim", "original", "candidateSet", "reviews", "dualApproval", "publicWindow", "courtTerminal",
                  "actualIssuance", "feeFinalization", "finalizedEconomics", "retainedSourceConfirmation", "nativeFinal", "ownCertification")
        stable = observer.same_receipts([{k: v["state"][k] for k in fields} for v in views],
                                        "four peers disagree on immutable Claim receipts")
        block = observer.hash64(stable["original"]["block"])
        anchors = {block}
        for key in ("actualIssuance", "courtTerminal", "nativeFinal"):
            if stable[key] is not None:
                anchors.add(stable[key]["block"])
        rpc.selected_blocks(anchors)
        rpc.finish()
    receipt = dict(schema="misaka-public-claim-readback-v1", profile=args.profile_sha256, run=cfg["runId"],
                   peers=[n["p2pId"] for n in cfg["nodes"]], claim=claim, block=block,
                   observedPoints=[dict(block=v["selectedBlock"], root=v["nativePostStateRoot"]) for v in views],
                   state=stable)
    with args.output.open("x", encoding="utf-8") as out:
        json.dump(receipt, out, separators=(",", ":"))
        out.write("\n")


def utc(value):
    parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    require(parsed.utcoffset() is not None, "timestamp requires UTC offset")
    return parsed.timestamp()


def coverage(path, cfg, profile_sha, hours):
    period = cfg["sampleSeconds"]
    next_slot = 0
    first = previous = last = None
    expected = {n["name"]: n["p2pId"] for n in cfg["nodes"]}
    first_native = {}
    latest_native = {}
    with path.open(encoding="utf-8") as source:
        for line in source:
            row = json.loads(line, object_pairs_hook=pairs)
            require(row["schema"] == "misaka-testnet-sample-v1" and row["slot"] == next_slot
                    and row["profile"] == profile_sha and row["run"] == cfg["runId"] and row["hours"] == hours,
                    "missing, duplicate or mixed native sampling slots")
            require("error" not in row and len(row["nodes"]) == 4
                    and {n["node"]: n["peer"] for n in row["nodes"]} == expected, "incomplete native sample")
            require(0 <= row["elapsedNs"] <= period * 10**9, "RPC observation overran sampling period")
            for n in row["nodes"]:
                require(all(valid_id(n[k], 128) for k in ("role", "block", "root"))
                        and n["leases"] and all(valid_id(l, 128) for l in n["leases"]), "missing ROLE, lease or state identity")
                tip = (n["block"], number(n["blue"]), number(n["daa"]), number(n["nativeMs"]))
                if next_slot == 0:
                    first_native[n["node"]] = tip
                latest_native[n["node"]] = tip
            point = row["monotonicNs"]
            if previous is not None:
                require(point > previous and utc(row["utc"]) >= utc(last["utc"]), "clock went backwards")
            if first is None:
                first = row
            scheduled = min(next_slot * period, hours * 3600 + period)
            require(row["scheduledNs"] - first["scheduledNs"] == scheduled * 10**9, "sampling schedule changed")
            delay = (point - row["scheduledNs"]) / 10**9
            require(0 <= delay < period, "sampling slot outside its observation interval")
            previous, last = point, row
            next_slot += 1
    required = hours * 3600
    require(first is not None and next_slot == (required + period - 1) // period + 2, "incomplete sampling horizon")
    elapsed = (previous - first["monotonicNs"]) / 10**9
    require(elapsed >= required, "native sampling duration too short")
    for node, (block, blue, daa, clock) in first_native.items():
        last_block, last_blue, last_daa, last_clock = latest_native[node]
        require(last_block != block and last_blue > blue and last_daa > daa and last_clock > clock,
                "selected history or native clock did not advance for " + node)
    return dict(samples=next_slot, seconds=elapsed, startUtc=first["utc"], endUtc=last["utc"])


# These are external review subjects. The caller authenticates the review digest out-of-band.
# They are not additional on-chain votes or consensus parameters.
REVIEWS = {
    "independence": ("custodyAndControl", "signedRoleRegistration", "selectedReplayReceipts"),
    "publicRefutation": ("externalFilerCustody", "publicMaterialAcquisition", "paidFiling",
                         "selectedCourtDecision", "originalDeadlineAndLiability"),
    "economy": ("observedIssuance", "settlementAndPositionBalances", "spendableReinvestment",
                "naturalWinRateReview"),
    "unattended24": ("deploymentAndCollectorCoverage", "interventionJournal", "fundingJournal"),
    "unattended168": ("deploymentAndCollectorCoverage", "interventionJournal", "fundingJournal"),
}


def review(group, keys, base):
    require(group["decision"] == "accepted" and isinstance(group["reviewer"], str) and group["reviewer"].strip(),
            "external review pending or rejected")
    for k in keys:
        pin(base, group["evidence"][k])
    return group["reviewer"]


def check_win_positions(reducer, inputs):
    # Evaluate the same last selected-branch observations as the timing reducer.
    issues = []
    events, _ = reducer.select_events(inputs, issues)
    require(not issues, "unresolved selected-branch observations")
    window = inputs["window"]
    for event in events:
        if event["kind"] != "natural_win":
            continue
        require(valid_id(event["claim_id"], 128) and valid_id(event["native_block"], 128),
                "natural win lacks native Claim or block identity")
        span = reducer.bounds(event)
        if span and span[0] == window["monotonic_domain"]:
            _, low, high = span
            start, end = window["start_monotonic_ns"], window["end_monotonic_ns"]
        else:
            require(event["timestamp_basis"] == "occurrence", "natural win lacks a comparable occurrence time")
            low = high = utc(event["utc"])
            start, end = utc(window["start_utc"]), utc(window["end_utc"])
        require((event["in_window"] is True and start <= low <= high < end)
                or (event["in_window"] is False and (high < start or low >= end)),
                "natural win position differs from the measured window")
    return events


def check_worker_coverage(deployment, timing_hash, window):
    """Use reviewed worker availability, independent of the network sample rate or Job duration."""
    require(deployment.get("timingInputSha256") == timing_hash, "worker coverage belongs to another observation")
    covered = utc(window["start_utc"])
    end = utc(window["end_utc"])
    spans = deployment.get("workerCoverage")
    require(isinstance(spans, list) and spans, "missing worker coverage")
    for span in spans:
        start, stop = utc(span["startUtc"]), utc(span["endUtc"])
        require(span["scheduleComplete"] is True and span["running"] is True
                and start <= covered < stop, "worker stopped or schedule coverage gap")
        covered = stop
    require(covered >= end, "worker coverage ends before experiment")


def check_cycle_window(reducer, window, rows):
    """Check actual starts against the half-open observation window, without a rate quota."""
    start, end = window["start_monotonic_ns"], window["end_monotonic_ns"]
    utc_start = datetime.fromisoformat(window["start_utc"].replace("Z", "+00:00"))
    starts = 0
    for row in rows:
        event = row["first_actual_start"]
        span = reducer.bounds(event)
        if span and span[0] == window["monotonic_domain"]:
            _, low, high = span
        else:
            require(event["timestamp_basis"] == "occurrence", "cycle start lacks a comparable occurrence time")
            stamp = datetime.fromisoformat(event["utc"].replace("Z", "+00:00"))
            delta = stamp - utc_start
            low = high = start + (delta.days * 86400 + delta.seconds) * 10**9 + delta.microseconds * 1000
        require(start <= low <= high < end, "cycle start outside the worker window")
        starts += 1
    require(starts >= 2, "insufficient cycle starts inside the worker window")


def inference_intervals(reducer, window, events):
    """Measure actual worker entries separately from the Job schedule, never across a restart."""
    jobs = {e["job_id"]: e for e in events if e["kind"] == "job_started"}
    scope = ("run_id", "stream_id", "cycle", "lease_id", "generation", "profile_id", "node_id", "boot_id")
    first = {}
    observed_jobs = set()
    for event in events:
        if event["kind"] != "inference_started":
            continue
        job = jobs.get(event["job_id"])
        require(job is not None and all(job.get(k) == event.get(k) for k in scope),
                "inference start does not match its original Job")
        start, entry = reducer.bounds(job), reducer.bounds(event)
        require(start and entry and event["timestamp_basis"] == "occurrence"
                and start[0] == entry[0] and start[2] <= entry[1],
                "inference start lacks a comparable worker clock or predates its Job")
        # The native event adapter carries the boot in the clock domain.
        native = re.fullmatch(r"std::Instant/boot/([^/]+)/process/([^/]+)", entry[0])
        boot = event.get("boot_id", native[1] if native else None)
        require(isinstance(boot, str) and boot and boot != "unavailable"
                and (not native or native[1] == boot), "inference worker boot unavailable or inconsistent")
        # The worker's domain binds its boot and process. UTC can locate a
        # different local clock in the window, never supply an interval.
        if entry[0] == window["monotonic_domain"]:
            inside = window["start_monotonic_ns"] <= entry[1] < window["end_monotonic_ns"]
        else:
            inside = utc(window["start_utc"]) <= utc(event["utc"]) < utc(window["end_utc"])
        require(inside, "inference start outside the worker window")
        key = (event["node_id"], event["stream_id"], boot, entry[0])
        observed_jobs.add(event["job_id"])
        by_cycle = first.setdefault(key, {})
        cycle = event["cycle"]
        by_cycle[cycle] = min(entry[1], by_cycle.get(cycle, entry[1]))
    gaps = []
    for cycles in first.values():
        for cycle, stamp in cycles.items():
            if cycle - 1 in cycles:
                elapsed = stamp - cycles[cycle - 1]
                require(elapsed > 0, "unordered inference starts")
                gaps.append(elapsed / 10**9)
    require(gaps, "missing consecutive inference starts on the same worker clock")
    return dict(reducer.summary(gaps), jobsWithStart=len(observed_jobs), jobsWithoutStart=len(jobs) - len(observed_jobs))


def native_approval_parties(state):
    approval = state["dualApproval"]
    miners = approval["operators"]
    require(isinstance(miners, list) and len(miners) == 3 and all(valid_id(m, 128) for m in miners)
            and len(set(miners)) == 3 and miners[0] == state["original"]["minerOperator"]
            and valid_id(approval["id"], 128) and valid_id(approval["work"], 128)
            and approval["work"] == state["original"]["work"], "invalid original parties or approval")
    return miners


def check_native_review_allocations(state, miners):
    approval = state["dualApproval"]
    rows = sorted(state["reviews"], key=lambda r: r["role"] != "G14")
    require([r["role"] for r in rows] == ["G14", "GateC"]
            and all(r["acceptedReplayRowPresent"] is True for r in rows)
            and [r["selectedReviewer"]["operator"] for r in rows] == miners[1:]
            and len(approval["allocations"]) == len(approval["approvalIds"]) == 2
            and all(len(set(ids)) == 2 and all(valid_id(i, 128) for i in ids)
                    for ids in (approval["allocations"], approval["approvalIds"]))
            and [r["allocation"]["id"] for r in rows] == approval["allocations"]
            and all(r["allocation"]["selectedCandidate"] == r["selectedReviewer"]["panel"]
                    and valid_id(r["selectedReviewer"]["panel"], 128)
                    and valid_id(r["selectedReviewer"]["controlGroup"], 128) for r in rows)
            and rows[0]["selectedReviewer"]["controlGroup"] != rows[1]["selectedReviewer"]["controlGroup"],
            "selected independent reviewer receipts missing")
    candidate_set = state["candidateSet"]["id"]
    draws = [row["randomness"] for row in rows]
    require(valid_id(candidate_set, 128)
            and all(draw["role"] == row["role"]
                    and draw["candidateSet"] == row["allocation"]["candidateSet"] == candidate_set
                    and draw == row["allocation"]["randomness"]
                    and all(valid_id(draw[field], 128) for field in ("round", "certificate", "commitment"))
                    for row, draw in zip(rows, draws))
            and draws[0]["round"] != draws[1]["round"]
            and draws[0]["certificate"] != draws[1]["certificate"],
            "review allocations lack distinct native draws for the frozen candidate set")
    return rows


def check_issuance(state, claim):
    issuance, fees = state["actualIssuance"], state["feeFinalization"]
    quote = issuance["quote"]
    proof, final = state["retainedSourceConfirmation"], state["nativeFinal"]
    require(state["courtTerminal"]["kind"] == "ClosedVerified"
            and proof["version"] == 1 and proof["complete"] is True and proof["monetaryConsumptionChecked"] is True
            and state["courtTerminal"]["claim"] == proof["claim"] == final["claim"] == claim
            and proof["finalId"] == final["id"] and proof["finalBlock"] == final["block"]
            and proof["finalSubject"] == final["subject"] and proof["selectedParent"] == issuance["source"]
            and proof["ownWork"] == final["work"] == issuance["work"]
            and issuance["work"] == state["original"]["work"] and issuance["reservation"] == state["original"]["reservation"]
            and quote == state["finalizedEconomics"] and quote["claim"] == claim
            and quote["fee_finalization"] == fees["id"], "issuance or maturity receipt differs")

    own = state["ownCertification"]
    require(own["certificate"] == proof["ownCertificate"] and valid_id(own["certificate"], 128)
            and own["originalBlock"] == state["original"]["block"], "source certificate differs")
    rows = proof["confirmations"]
    require(isinstance(rows, list) and 1 <= len(rows) <= 64 and number(proof["count"]) == len(rows),
            "missing or incomplete confirming Work")
    issuance_daa = number(proof["issuanceDaa"])
    total = 0
    for row in rows:
        require(all(valid_id(row[key], 128) for key in ("work", "attempt", "certificate", "originalBlock",
                    "acceptedBlock", "executionAnchor", "weightLittleEndianHex"))
                and row["work"] != proof["ownWork"] and number(row["acceptedDaa"]) <= issuance_daa,
                "invalid confirming Work or acceptance point")
        total += int.from_bytes(bytes.fromhex(row["weightLittleEndianHex"]), "little")
    require(all(len({row[key] for row in rows}) == len(rows) for key in ("work", "attempt"))
            and number(proof["depth"]) == len({row["executionAnchor"] for row in rows})
            and valid_id(proof["totalWorkLittleEndianHex"], 128)
            and total == int.from_bytes(bytes.fromhex(proof["totalWorkLittleEndianHex"]), "little"),
            "confirmation count, depth or accumulated Work differs")


def assess(args, cfg):
    dossier = args.review.resolve()
    raw = dossier.read_bytes()
    require(digest(raw) == validate_digest(args.review_sha256), "external review digest mismatch")
    doc = json.loads(raw, object_pairs_hook=pairs)
    require(doc["schema"] == "misaka-testnet-reviewed-evidence-v1" and doc["profile"] == args.profile_sha256
            and doc["run"] == cfg["runId"], "external review pertains to another run")
    base = dossier.parent
    results = {}
    def check(name, fn):
        try:
            results[name] = dict(status="PASS", observation=fn())
        except (OSError, ValueError, KeyError, TypeError, IndexError, AttributeError) as e:
            results[name] = dict(status="NOT_ESTABLISHED", reason=str(e))

    def native(group):
        captured = read(pin(base, group["claimReadback"]))
        require(captured["schema"] == "misaka-public-claim-readback-v1" and captured["run"] == cfg["runId"]
                and captured["profile"] == args.profile_sha256 and captured["claim"] == group["claim"]
                and captured["state"]["claim"] == group["claim"]
                and captured["peers"] == [n["p2pId"] for n in cfg["nodes"]], "Claim snapshot scope differs")
        require(valid_id(captured["claim"], 128) and valid_id(captured["block"], 128)
                and captured["block"] == captured["state"]["original"]["block"]
                and len(captured["observedPoints"]) == 4
                and all(valid_id(v[k], 128) for v in captured["observedPoints"] for k in ("root", "block")),
                "invalid native Claim capture")
        return captured

    def adjudication(name):
        group = doc[name]
        reviewer = review(group, REVIEWS[name], base)
        captured = native(group)
        state = captured["state"]
        miners = native_approval_parties(state)
        approval = state["dualApproval"]
        actors = group["actualControllers" if name == "independence" else "partyControllers"]
        require(set(actors) == set(miners) and all(isinstance(v, str) and v and v == v.strip()
                for v in actors.values()), "incomplete or ambiguous controller identity")
        if name == "independence":
            require(len(set(actors.values())) == 3, "common or missing real operator")
            check_native_review_allocations(state, miners)
        else:
            window, terminal = state["publicWindow"], state["courtTerminal"]
            require(window["claim"] == terminal["claim"] == group["claim"]
                    and window["originalBlock"] == state["original"]["block"] and window["approval"] == approval["id"]
                    and valid_id(window["supply"], 128) and valid_id(terminal["block"], 128)
                    and terminal["version"] == 2
                    and number(window["closedMs"]) - number(window["openedMs"]) == 21_600_000
                    and number(terminal["closedMs"]) >= number(window["closedMs"]),
                    "public refutation opportunity differs from original contract")
            filer = group["filerController"]
            require(terminal["kind"] == "ClosedRefuted" and isinstance(filer, str)
                    and filer and filer == filer.strip() and filer not in actors.values(),
                    "third-party or Court decision review differs")
        return dict(reviewer=reviewer, claim=group["claim"], block=captured["block"])

    for name in ("independence", "publicRefutation"):
        check(name, lambda: adjudication(name))
    reducer = module("testnet_timing", CONTROLLER / "timing/timing_analysis_v3.py")

    def horizon(hours):
        key = "unattended" + str(hours)
        group = doc[key]
        reviewer = review(group, REVIEWS[key], base)
        deployment = read(pin(base, group["evidence"]["deploymentAndCollectorCoverage"]))
        require(deployment["run"] == cfg["runId"] and deployment["profile"] == args.profile_sha256
                and deployment["sourceCommit"] == cfg["source"]["fullCommit"]
                and deployment["nodeSha256ByPeer"] == {n["p2pId"]: cfg["candidateNodeSha256"] for n in cfg["nodes"]},
                "deployed binary differs from the fixed candidate")
        for key in ("interventionJournal", "fundingJournal"):
            journal = read(pin(base, group["evidence"][key]))
            require(journal["run"] == cfg["runId"] and journal["profile"] == args.profile_sha256
                    and journal["complete"] is True and journal["manualActions"] == [],
                    "manual intervention or incomplete audit")
        observed = coverage(pin(base, group["samples"]), cfg, args.profile_sha256, hours)
        inputs = read(pin(base, group["timingInput"]))
        require(inputs["run_id"] == cfg["runId"] and inputs["evidence_kind"] == "live"
                and set(inputs["expected_nodes"]) == {n["name"] for n in cfg["nodes"]}, "mismatched timing provenance")
        window = inputs["window"]
        # Capture may start before or finish after the worker experiment.
        # All cycles and wins in the reported interval need native coverage.
        for evidence_key in REVIEWS["unattended" + str(hours)]:
            journal = read(pin(base, group["evidence"][evidence_key]))
            require(utc(journal["startUtc"]) <= utc(window["start_utc"])
                    and utc(journal["endUtc"]) >= utc(window["end_utc"]), "audit journal does not span experiment")
        start, end = utc(window["start_utc"]), utc(window["end_utc"])
        require(utc(observed["startUtc"]) <= start and end <= utc(observed["endUtc"]),
                "native observations do not span the full worker measurement window")
        require(end - start >= hours * 3600, "insufficient worker wall-time coverage")
        check_worker_coverage(deployment, group["timingInput"]["sha256"], window)
        timed = reducer.analyze(inputs)
        require(timed["experiment_started"] and timed["window"]["elapsed_seconds"] >= hours * 3600
                and not any(timed[k] for k in ("observation_issues", "stage_contract_issues",
                                                "stage_source_linkage_issues", "cadence_findings")), "timing or linkage gap")
        require(timed["cadence"]["successive_starts_observed"], "missing or unordered scheduled cycle starts")
        check_cycle_window(reducer, window, timed["cadence"]["cycle_rows"])
        require(timed["generation_handovers"] and all(h["status"] == "OBSERVED" for h in timed["generation_handovers"]),
                "generation transition unobserved")
        require(timed["natural_wins"]["status"] == "MEASURED_WINDOW_RATE", "natural win rate unobserved")
        selected = check_win_positions(reducer, inputs)
        measured = inference_intervals(reducer, window, selected)
        return dict(inferenceIntervalsSeconds=measured, reviewer=reviewer, coverage=observed, opportunities=len(timed["cadence"]["cycle_rows"]),
                    cycleIntervalsSeconds=timed["cadence"]["exact_interval_summary_seconds"],
                    naturalWins=timed["natural_wins"]["complete_count"],
                    secondsPerWin=timed["natural_wins"]["estimated_mean_seconds_per_win"])

    for hours in HORIZONS:
        check("unattended" + str(hours), lambda: horizon(hours))

    def economics():
        require(results["unattended168"]["status"] == "PASS", "seven-day natural win measurement required")
        group = doc["economy"]
        reviewer = review(group, REVIEWS["economy"], base)
        state = native(group)["state"]
        issuance, fees = state["actualIssuance"], state["feeFinalization"]
        quote = issuance["quote"]
        check_issuance(state, group["claim"])
        nominal, panel, paid, reimbursement, unissued, issued = [
            number(quote[k]) for k in ("nominal_sompi", "panel_budget_sompi", "paid_service_sompi",
                                       "reimbursement_sompi", "unissued_sompi", "issued_sompi")]
        require(nominal > 0 and panel == nominal // 20 and paid == number(fees["paidServiceSompi"])
                and reimbursement == min(panel, paid) and panel == reimbursement + unissued
                and issued + unissued == nominal, "settled funds do not reconcile")
        return dict(reviewer=reviewer, claim=group["claim"], issuedSompi=issued)
    check("economy", economics)

    def certification():
        require(all(v["status"] == "PASS" for v in results.values()), "outstanding Testnet evidence")
        final = doc["certification"]
        require(set(final["rfcs"]) == {f"{n:04}" for n in range(1, 21)}, "RFC 0001–0020 review incomplete")
        for n, evidence in final["rfcs"].items():
            for category in ("rfc", "adr"):
                matches = list((ROOT / "docs" / category).glob(n + "-*.md"))
                require(len(matches) == 1 and file_digest(matches[0]) == validate_digest(evidence[category]),
                        "normative document differs for " + n)
            review(evidence, ("acceptance",), base)
        return review(final, ("issuedCertification",), base)
    check("certification", certification)
    return dict(run=cfg["runId"], profile=args.profile_sha256, reviewSha256=args.review_sha256,
                results=results, complete=results["certification"]["status"] == "PASS")


def verify_checkout(cfg):
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    require(head == cfg["source"]["fullCommit"], "qualification commit differs from the reviewed source")
    changes = subprocess.check_output(["git", "status", "--porcelain", "--untracked-files=all"], cwd=ROOT)
    require(not changes, "qualification requires the reviewed clean checkout")
    require(file_digest(ROOT / "scripts/drills/misaka_wrpc_json.py") == cfg["source"]["wrpcClientSha256"],
            "wRPC client differs from reviewed source")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", type=Path, required=True)
    parser.add_argument("--profile-sha256", required=True)
    sub = parser.add_subparsers(dest="command", required=True)
    capture = sub.add_parser("collect")
    capture.add_argument("--hours", type=int, choices=HORIZONS, required=True)
    capture.add_argument("--output", type=Path, required=True)
    claim = sub.add_parser("claim")
    claim.add_argument("--claim", required=True)
    claim.add_argument("--output", type=Path, required=True)
    decision = sub.add_parser("assess")
    decision.add_argument("--review", type=Path, required=True)
    decision.add_argument("--review-sha256", required=True, help="authenticated digest from external qualification review")
    args = parser.parse_args()
    try:
        cfg = profile(args.profile, args.profile_sha256)
        verify_checkout(cfg)
        if args.command == "collect":
            collect(args, cfg)
            return 0
        if args.command == "claim":
            claim_snapshot(args, cfg)
            return 0
        report = assess(args, cfg)
        verify_checkout(cfg)
        print(json.dumps(report, indent=2, ensure_ascii=False))
        return 0 if report["complete"] else 1
    except (OSError, ValueError, TypeError, KeyError, RuntimeError, AttributeError, subprocess.SubprocessError) as e:
        print(str(e), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
