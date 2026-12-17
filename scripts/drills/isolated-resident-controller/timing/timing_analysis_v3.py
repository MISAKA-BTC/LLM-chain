#!/usr/bin/env python3
"""Offline PALW timing reducer. No RPC, subprocess, signing, clock, or node control."""
from __future__ import annotations
import argparse
from collections import defaultdict
from datetime import datetime
import hashlib
import json
import math
from pathlib import Path

SCHEMA = "palw-600s-observations-v1"
REPORT_SCHEMA = "palw-600s-timing-report-v1"
ROOT = Path(__file__).resolve().parent
CYCLE_SECONDS = 600
NS = 1_000_000_000
KINDS = {
    "api_status", "observation_gap", "node_restart", "job_registered",
    "job_started", "job_resumed", "tb1_published", "inference_started",
    "inference_finished", "g14_started", "g14_finished", "gate_c_started",
    "gate_c_finished", "natural_win", "final_accepted", "handover_certified",
    "generation_activated", "trial_completed",
}
CHAIN_FOUR = {"natural_win", "handover_certified", "generation_activated", "final_accepted"}
REQUIRED_EVENT = {
    "run_id", "node_id", "kind", "event_key", "observation_seq",
    "job_id", "cycle", "lease_id", "generation", "stream_id",
    "utc", "monotonic_ns", "monotonic_domain", "native_ms",
    "scheduled_monotonic_ns", "scheduled_native_ms", "timestamp_basis",
    "selected_state", "selection_checkpoint", "api_status", "missing_data",
}
IMMUTABLE = (
    "kind", "job_id", "cycle", "lease_id", "generation", "stream_id",
    "claim_id", "ticket_hex", "target_hex", "in_window", "native_block", "profile_id",
)
STAGES = {
    "inference": ("inference_started", "inference_finished"),
    "g14_replay": ("g14_started", "g14_finished"),
    "gate_c_replay": ("gate_c_started", "gate_c_finished"),
    "start_to_tb1": ("job_started", "tb1_published"),
    "start_to_final": ("job_started", "final_accepted"),
}


class InputError(ValueError):
    pass


def require(ok, why):
    if not ok:
        raise InputError(why)


def uint(value):
    return type(value) is int and value >= 0


def utc(value):
    if value is None:
        return None
    require(isinstance(value, str), "UTC must be an ISO-8601 string or null")
    try:
        out = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as error:
        raise InputError("invalid UTC timestamp") from error
    require(out.tzinfo is not None and out.utcoffset().total_seconds() == 0,
            "UTC timestamp must have an explicit UTC offset")
    return out


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def bounds(event):
    """Only actual/bounded occurrence evidence can supply event elapsed time."""
    domain = event.get("monotonic_domain")
    if not isinstance(domain, str) or not domain:
        return None
    basis = event.get("timestamp_basis")
    if basis == "occurrence" and uint(event.get("monotonic_ns")):
        t = event["monotonic_ns"]
        return domain, t, t
    if basis == "bounded_occurrence":
        low, high = event.get("monotonic_lower_ns"), event.get("monotonic_upper_ns")
        if uint(low) and uint(high) and low <= high:
            return domain, low, high
    return None


def interval(first, last, allow_negative=False):
    a, b = bounds(first), bounds(last)
    result = {"status": "UNDETERMINED", "seconds": None,
              "lower_seconds": None, "upper_seconds": None,
              "native_seconds_diagnostic": None}
    if uint(first.get("native_ms")) and uint(last.get("native_ms")):
        result["native_seconds_diagnostic"] = (last["native_ms"] - first["native_ms"]) / 1000
    if not a or not b:
        result["reason"] = "actual occurrence timestamps unavailable"
    elif a[0] != b[0]:
        result["reason"] = "different monotonic domains; no cross-process subtraction"
    elif b[2] < a[1] and not allow_negative:
        result["reason"] = "monotonic event order reversed"
    else:
        low, high = (b[1] - a[2]) / NS, (b[2] - a[1]) / NS
        result.update(status="MEASURED" if low == high else "BOUNDED",
                      seconds=low if low == high else None,
                      lower_seconds=low, upper_seconds=high)
    return result


def summary(values):
    if not values:
        return {"count": 0, "mean": None, "p50": None, "p95": None, "max": None}
    values = sorted(values)
    def quantile(q):
        at = (len(values) - 1) * q
        lo, hi = math.floor(at), math.ceil(at)
        return values[lo] + (values[hi] - values[lo]) * (at - lo)
    return {"count": len(values), "mean": sum(values) / len(values),
            "p50": quantile(.5), "p95": quantile(.95), "max": values[-1]}


def validate(document):
    require(isinstance(document, dict) and document.get("schema") == SCHEMA, "wrong observation schema")
    require(document.get("evidence_kind") in {"live", "fixture"}, "evidence kind must be explicit")
    require(type(document.get("experiment_started")) is bool, "experiment_started must be explicit")
    run = document.get("run_id")
    require(isinstance(run, str) and bool(run), "run_id required")
    nodes = document.get("expected_nodes")
    require(isinstance(nodes, list) and len(nodes) == 4 and len(set(nodes)) == 4
            and all(isinstance(n, str) and n for n in nodes), "exact four distinct nodes required")
    require(isinstance(document.get("window"), dict), "explicit observation window required")
    require(isinstance(document.get("events"), list), "events must be a list")
    require(len(document["events"]) <= 1_000_000, "bounded input exceeded")
    checkpoint = document.get("selection_checkpoint")
    require(checkpoint is None or isinstance(checkpoint, str), "invalid selection checkpoint")
    plan_keys = set()
    for p in document.get("schedule", []):
        require(isinstance(p.get("stream_id"), str) and uint(p.get("cycle")), "invalid schedule opportunity")
        key = (p["stream_id"], p["cycle"])
        require(key not in plan_keys, "duplicate planned stream/cycle")
        plan_keys.add(key)
        require(p.get("lease_id") is not None and p.get("generation") is not None,
                "schedule requires exact lease/generation")
    for event in document["events"]:
        require(REQUIRED_EVENT <= event.keys(), "event lacks explicit required fields")
        require(event["run_id"] == run, "mixed run IDs are forbidden")
        require(event["node_id"] in nodes, "event node outside fixed four")
        require(event["kind"] in KINDS, "unknown event kind")
        require(isinstance(event["event_key"], str) and event["event_key"], "stable event_key required")
        require(uint(event["observation_seq"]), "observation_seq must be unsigned")
        require(event["cycle"] is None or uint(event["cycle"]), "invalid cycle")
        require(event["selected_state"] in {"selected", "removed", "unknown", "not_applicable"},
                "explicit selected/reorg state required")
        require(event["api_status"] in {"available", "unsupported", "error", "missing"}, "invalid API status")
        require(isinstance(event["missing_data"], list), "missing_data must be explicit")
        require(event["timestamp_basis"] in
                {"occurrence", "bounded_occurrence", "first_seen", "schedule", "registration", "unavailable"},
                "invalid timestamp basis")
        for field in ("monotonic_ns", "native_ms", "scheduled_monotonic_ns", "scheduled_native_ms"):
            require(event[field] is None or uint(event[field]), "invalid " + field)
        utc(event["utc"])
    return document


def valid_minimal_ticket(ticket_hex, target_hex):
    """Accept legacy hex or the native 33-byte zero-extended Minimal target.

    RFC-0013 Minimal theta_cap stays strictly below 2**256. The generic
    FOW1 all-winning boundary is not an admissible Minimal natural target.
    """
    hexdigits = frozenset("0123456789abcdefABCDEF")
    if not isinstance(ticket_hex, str) or not isinstance(target_hex, str):
        return False
    if not 1 <= len(ticket_hex) <= 64:
        return False
    if not (1 <= len(target_hex) <= 64 or (len(target_hex) == 66 and target_hex[:2] == "00")):
        return False
    if not all(c in hexdigits for c in ticket_hex + target_hex):
        return False
    ticket, target = int(ticket_hex, 16), int(target_hex, 16)
    return 0 <= ticket < target < 2**256


def select_events(document, issues):
    grouped, selected, excluded = defaultdict(list), [], []
    for event in document["events"]:
        if event["api_status"] != "available":
            issues.append("API_" + event["api_status"].upper() + ":" + event["node_id"])
        if event["missing_data"] or event["kind"] == "observation_gap":
            issues.append("OBSERVATION_MISSING:" + event["event_key"])
        # A natural Original keeps one identity across transport/observer aliases.
        # Latest per-node selection is resolved BEFORE counting or excluding it.
        identity = (event["kind"], "claim", event["claim_id"]) if (
            event["kind"] == "natural_win" and isinstance(event.get("claim_id"), str)
            and event["claim_id"]) else (event["kind"], "event", event["event_key"])
        grouped[identity].append(event)
    expected = set(document["expected_nodes"])
    checkpoint = document.get("selection_checkpoint")
    for identity, rows in sorted(grouped.items()):
        key = "/".join(identity)
        first = rows[0]
        if any(any(r.get(k) != first.get(k) for k in IMMUTABLE) for r in rows):
            issues.append("CONFLICTING_EVENT_IDENTITY:" + key)
            continue
        latest = {}
        conflict = False
        for row in rows:
            prior = latest.get(row["node_id"])
            if prior is not None and row["observation_seq"] == prior["observation_seq"] and (
                canonical({k:v for k,v in row.items() if k != "event_key"}) !=
                canonical({k:v for k,v in prior.items() if k != "event_key"})):
                conflict = True
            if prior is None or row["observation_seq"] > prior["observation_seq"]:
                latest[row["node_id"]] = row
        if conflict:
            issues.append("CONFLICTING_OBSERVATION_SEQUENCE:" + key)
            continue
        rows = list(latest.values())
        if first["kind"] in {"api_status", "observation_gap", "node_restart"}:
            selected.append(rows[0])
            continue
        states = {r["selected_state"] for r in rows}
        if first["kind"] in CHAIN_FOUR and set(latest) != expected:
            issues.append("INCOMPLETE_FOUR_NODE_SELECTION:" + key)
            continue
        if states == {"removed"}:
            excluded.append({"event_key": key, "kind": first["kind"], "reason": "removed_by_reorg",
                             "claim_id": first.get("claim_id")})
            continue
        if states != {"selected"} or not checkpoint or any(r["selection_checkpoint"] != checkpoint for r in rows):
            issues.append("UNRESOLVED_SELECTED_BRANCH:" + key)
            continue
        if first["kind"] in CHAIN_FOUR and any(r.get("native_receipt_verified") is not True for r in rows):
            issues.append("UNVERIFIED_NATIVE_RECEIPT:" + key)
            continue
        timed = [r for r in rows if bounds(r)]
        if timed:
            grouped_times = defaultdict(set)
            for row in timed:
                b = bounds(row)
                grouped_times[b[0]].add(b[1:])
            if any(len(times) > 1 for times in grouped_times.values()):
                issues.append("CONFLICTING_OCCURRENCE_TIME:" + key)
                continue
            chosen = next((r for r in timed if r["monotonic_domain"] ==
                           document["window"].get("monotonic_domain")), timed[0])
        else:
            chosen = rows[0]
        chosen = dict(chosen, observed_nodes=sorted(latest), observations_deduplicated=len(grouped[identity]) - 1)
        selected.append(chosen)
    return selected, excluded


def window_status(document, issues):
    w = document["window"]
    start, end = w.get("start_monotonic_ns"), w.get("end_monotonic_ns")
    elapsed = None
    if uint(start) and uint(end) and end > start and w.get("monotonic_domain"):
        elapsed = (end - start) / NS
    else:
        issues.append("EXPERIMENT_ELAPSED_UNAVAILABLE")
    if document["experiment_started"] is not True:
        issues.append("EXPERIMENT_NOT_STARTED")
    if w.get("closed") is not True:
        issues.append("OBSERVATION_WINDOW_NOT_CLOSED")
    if w.get("clock_continuity_verified") is not True:
        issues.append("CLOCK_CONTINUITY_UNVERIFIED")
    coverage = w.get("coverage_by_node", {})
    for node in document["expected_nodes"]:
        if coverage.get(node) is not True:
            issues.append("INCOMPLETE_NODE_COVERAGE:" + node)
    native = None
    if uint(w.get("native_start_ms")) and uint(w.get("native_end_ms")):
        native = (w["native_end_ms"] - w["native_start_ms"]) / 1000
    utc_elapsed = None
    if w.get("start_utc") is not None and w.get("end_utc") is not None:
        utc_elapsed = (utc(w["end_utc"]) - utc(w["start_utc"])).total_seconds()
        if utc_elapsed < 0:
            issues.append("UTC_WENT_BACKWARDS")
    return {"elapsed_seconds": elapsed, "utc_elapsed_seconds_diagnostic": utc_elapsed,
            "native_elapsed_seconds_diagnostic": native,
            "native_to_monotonic_ratio_diagnostic": native / elapsed if elapsed and native is not None else None,
            "clock_substitution_permitted": False}


def timing(event):
    if not event:
        return None
    return {k: event.get(k) for k in (
        "event_key", "job_id", "cycle", "lease_id", "generation", "node_id",
        "utc", "monotonic_ns", "monotonic_domain", "native_ms", "timestamp_basis",
        "monotonic_lower_ns", "monotonic_upper_ns")}


def analyze(document):
    validate(document)
    issues = []
    window = window_status(document, issues)
    events, excluded = select_events(document, issues)
    rate_base_issues = list(issues)
    starts = [e for e in events if e["kind"] == "job_started"]
    plans = {(p["stream_id"], p["cycle"]): p for p in document.get("schedule", [])}
    by_cycle, by_job = defaultdict(list), defaultdict(list)
    findings, missing, unexpected = [], [], []
    for event in starts:
        if event["job_id"] is None or event["cycle"] is None or event["stream_id"] is None:
            issues.append("ACTUAL_START_IDENTITY_MISSING:" + event["event_key"])
            continue
        by_job[event["job_id"]].append(event)
        key = (event["stream_id"], event["cycle"])
        by_cycle[key].append(event)
        p = plans.get(key)
        if p is None:
            unexpected.append({"event_key": event["event_key"], "reason": "unplanned_start"})
        elif event["generation"] != p["generation"] or event["lease_id"] != p["lease_id"]:
            unexpected.append({"event_key": event["event_key"], "reason": "wrong_generation_or_lease",
                               "expected_generation": p["generation"], "actual_generation": event["generation"]})
    duplicate_jobs = {job: [e["event_key"] for e in rows] for job, rows in by_job.items() if len(rows) > 1}
    for key, p in plans.items():
        if key not in by_cycle:
            missing.append({"stream_id": key[0], "cycle": key[1], "lease_id": p["lease_id"],
                            "generation": p["generation"],
                            "status": "MISSING_START" if not issues else "UNOBSERVED"})
    cycle_rows = []
    for key, rows in sorted(by_cycle.items()):
        # Multiple distinct Jobs in one opportunity are allowed, never extra cycle successes.
        timed = [e for e in rows if bounds(e)]
        comparable = len({bounds(e)[0] for e in timed}) <= 1
        chosen = min(timed, key=lambda e: bounds(e)[1]) if timed and comparable else rows[0]
        if len(timed) != len(rows) or not comparable:
            issues.append("CYCLE_START_ORDER_UNDETERMINED:" + str(key))
        p = plans.get(key)
        delay = {"status": "UNDETERMINED", "seconds": None}
        if p and uint(p.get("scheduled_monotonic_ns")):
            scheduled = {"timestamp_basis": "occurrence", "monotonic_ns": p["scheduled_monotonic_ns"],
                         "monotonic_domain": p.get("monotonic_domain"), "native_ms": p.get("scheduled_native_ms")}
            delay = interval(scheduled, chosen, allow_negative=True)
        cycle_rows.append({"stream_id": key[0], "cycle": key[1], "job_count": len(rows),
                           "first_actual_start": timing(chosen), "planned": p, "planned_delay": delay,
                           "_event": chosen})
    interval_rows = []
    by_stream = defaultdict(list)
    for row in cycle_rows:
        by_stream[row["stream_id"]].append(row)
    for stream, rows in by_stream.items():
        for previous, current in zip(rows, rows[1:]):
            measured = interval(previous["_event"], current["_event"])
            low, high = measured.get("lower_seconds"), measured.get("upper_seconds")
            threshold = ("OVER_600" if low is not None and low > CYCLE_SECONDS else
                         "AT_OR_BELOW_600" if high is not None and high <= CYCLE_SECONDS else "UNDETERMINED")
            interval_rows.append(dict(stream_id=stream, from_cycle=previous["cycle"], to_cycle=current["cycle"],
                                      cycle_step=current["cycle"]-previous["cycle"],
                                      limit_assessment=threshold, **measured))
    for row in cycle_rows:
        row.pop("_event")
    if duplicate_jobs:
        findings.append("DUPLICATE_ACTUAL_JOB_START")
    if missing:
        findings.append("PLANNED_CYCLES_WITHOUT_OBSERVED_START")
    if unexpected:
        findings.append("UNEXPECTED_GENERATION_LEASE_OR_CYCLE")
    if not plans:
        issues.append("COMPLETE_CYCLE_SCHEDULE_UNAVAILABLE")
    if not interval_rows:
        issues.append("MULTIPLE_ACTUAL_STARTS_UNAVAILABLE")
    cadence_complete = not issues and not findings and all(
        r["lower_seconds"] is not None and r["lower_seconds"] > 0 and r["cycle_step"] == 1
        for r in interval_rows)
    # A bounded interval can prove order while straddling the historical reference.
    comparable_to_reference = all(r["limit_assessment"] != "UNDETERMINED" for r in interval_rows)
    over = any(r["limit_assessment"] == "OVER_600" for r in interval_rows)
    cadence_status = ("UNDETERMINED" if not cadence_complete or not comparable_to_reference else
                      "OBSERVED_INTERVAL_OVER_600_SECONDS" if over else "NO_OBSERVED_INTERVAL_OVER_600_SECONDS")

    wins, invalid_wins = {}, []
    for e in events:
        if e["kind"] != "natural_win":
            continue
        try:
            valid = (valid_minimal_ticket(e["ticket_hex"], e["target_hex"])
                     and isinstance(e.get("claim_id"), str) and bool(e["claim_id"]))
        except (KeyError, TypeError, ValueError):
            valid = False
        if not valid:
            invalid_wins.append(e["event_key"])
            continue
        if e.get("in_window") is not True:
            if e.get("in_window") is not False:
                invalid_wins.append(e["event_key"] + ":window_position_unknown")
            continue
        claim = e["claim_id"]
        if claim in wins and any(e.get(k) != wins[claim].get(k) for k in IMMUTABLE):
            invalid_wins.append(e["event_key"] + ":conflicting_claim")
            continue
        wins.setdefault(claim, e)
    if invalid_wins:
        issues.append("INVALID_OR_UNPLACED_NATURAL_WIN")
    rate_complete = not rate_base_issues and not invalid_wins
    n, elapsed = len(wins), window["elapsed_seconds"]
    cycle_win_counts = defaultdict(int)
    for e in wins.values():
        cycle_win_counts[(e["stream_id"], e["cycle"])] += 1
    counts = [dict(stream_id=k[0], cycle=k[1], selected_win_count=cycle_win_counts[k],
                   complete=rate_complete) for k in sorted(plans)]
    durations = []
    final_linkage_issues = []
    stage_contract_issues = []
    for job in sorted({e["job_id"] for e in starts if e["job_id"] is not None}):
        job_events = [e for e in events if e["job_id"] == job]
        row = {"job_id": job}
        anchors = [e for e in job_events if e["kind"] == "job_started"]
        scope_fields = ("run_id", "job_id", "cycle", "lease_id", "generation", "stream_id")
        for name, (start_kind, end_kind) in STAGES.items():
            first = [e for e in job_events if e["kind"] == start_kind]
            last = [e for e in job_events if e["kind"] == end_kind]
            if len(first) == len(last) == 1:
                scope = [anchors[0], first[0], last[0]] if len(anchors) == 1 else []
                bound = bool(scope) and all(all(e.get(k) is not None for k in scope_fields) for e in scope)
                bound = bound and all(
                    all(e.get(k) == scope[0].get(k) for k in scope_fields + ("profile_id",))
                    for e in scope[1:])
                if not bound:
                    stage_contract_issues.append({"job_id": job, "stage": name,
                        "start_event": first[0]["event_key"], "end_event": last[0]["event_key"]})
                    row[name] = {"status": "UNDETERMINED", "seconds": None,
                                 "reason": "stage endpoints do not bind the exact original Job lease/generation/cycle",
                                 "job_scope_verified": False}
                    continue
            if name == "start_to_final" and len(last) == 1:
                linked = any(w["job_id"] == job and w.get("claim_id") == last[0].get("claim_id") for w in wins.values())
                if not linked:
                    final_linkage_issues.append(last[0]["event_key"])
                    row[name] = {"status": "UNDETERMINED", "seconds": None,
                                 "reason": "Final is not linked to an observed natural Original of this exact Job"}
                    continue
            row[name] = interval(first[0], last[0]) if len(first) == len(last) == 1 else {
                "status": "UNDETERMINED", "seconds": None,
                "reason": "missing or multiple actual start/end events",
                "start_count": len(first), "end_count": len(last)}
        durations.append(row)

    handovers = []
    for p in document.get("handover_plans", []):
        stream, boundary = p["stream_id"], p["boundary_cycle"]
        old = [e for e in starts if e["stream_id"] == stream and e["generation"] == p["from_generation"]
               and uint(e["cycle"]) and e["cycle"] < boundary]
        new = [e for e in starts if e["stream_id"] == stream and e["generation"] == p["to_generation"]
               and uint(e["cycle"]) and e["cycle"] >= boundary]
        old_last = max(old, key=lambda e: e["cycle"]) if old else None
        new_first = min(new, key=lambda e: e["cycle"]) if new else None
        certs = [e for e in events if e["kind"] == "handover_certified" and e["stream_id"] == stream
                 and e["generation"] == p["to_generation"]]
        tb1 = [e for e in events if e["kind"] == "tb1_published" and e["stream_id"] == stream
               and e["generation"] == p["to_generation"]]
        first_tb1 = min(tb1, key=lambda e: e["cycle"]) if tb1 else None
        obsolete_starts = [e["event_key"] for e in starts if e["stream_id"] == stream
                           and e["generation"] == p["from_generation"] and uint(e["cycle"]) and e["cycle"] >= boundary]
        # Finishing an earlier Job after the boundary preserves existing obligations.
        continued_old = []
        boundary_ns = p.get("scheduled_monotonic_ns")
        for e in events:
            b = bounds(e)
            if (e["stream_id"] == stream and e["generation"] == p["from_generation"]
                and e["kind"] not in {"job_started", "job_registered"} and uint(e["cycle"])
                and e["cycle"] < boundary and b and uint(boundary_ns)
                and b[0] == p.get("monotonic_domain") and b[1] >= boundary_ns):
                continued_old.append(e["event_key"])
        cert_after_start = bool(new_first and uint(new_first.get("native_ms")) and any(
            uint(c.get("native_ms")) and c["native_ms"] > new_first["native_ms"] for c in certs))
        boundary_matched = bool(old_last and new_first and first_tb1
            and old_last["cycle"] == boundary - 1 and new_first["cycle"] == boundary
            and first_tb1["cycle"] == boundary)
        certificate_order_known = bool(certs and new_first)
        if certificate_order_known:
            for certificate in certs:
                if uint(certificate.get("native_ms")) and uint(new_first.get("native_ms")):
                    ordered = certificate["native_ms"] <= new_first["native_ms"]
                else:
                    measured = interval(certificate, new_first)
                    ordered = measured.get("lower_seconds") is not None and measured["lower_seconds"] >= 0
                certificate_order_known = certificate_order_known and ordered
        complete = (all((old_last, new_first, certs, first_tb1)) and not issues
                    and cadence_complete and boundary_matched and certificate_order_known
                    and not obsolete_starts and not cert_after_start)
        handover_issues = []
        if not cadence_complete:
            handover_issues.append("cycle_start_observations_incomplete_or_inconsistent")
        if not boundary_matched:
            handover_issues.append("exact_old_last_and_new_first_boundary_not_observed")
        if not certificate_order_known:
            handover_issues.append("successor_certificate_order_unobserved_or_inconsistent")
        handovers.append({"plan": p, "status": "OBSERVED" if complete else "UNDETERMINED",
                          "measurement_issues": handover_issues,
                          "boundary_sequence_matched": boundary_matched,
                          "certificate_order_known": certificate_order_known,
                          "old_generation_last_start": timing(old_last), "new_generation_first_start": timing(new_first),
                          "successor_certificates": [timing(e) for e in certs],
                          "certificate_after_first_start": cert_after_start,
                          "new_generation_first_tb1": timing(first_tb1),
                          "cross_generation_start_interval": interval(old_last, new_first) if old_last and new_first else None,
                          "unexpected_old_generation_starts": obsolete_starts,
                          "continuing_original_obligations": continued_old,
                          "continued_old_obligation_is_not_itself_failure": True})
    finals = [e for e in events if e["kind"] == "final_accepted" and bounds(e)]
    final_intervals = []
    for domain in sorted({bounds(e)[0] for e in finals}):
        ordered = sorted((e for e in finals if bounds(e)[0] == domain), key=lambda e: bounds(e)[1])
        final_intervals.extend(interval(a, b) for a, b in zip(ordered, ordered[1:]))
    issues = sorted(set(issues))
    return {
        "schema": REPORT_SCHEMA, "run_id": document["run_id"], "evidence_kind": document["evidence_kind"],
        "evidence_scope": "SYNTHETIC_FIXTURE_ONLY" if document["evidence_kind"] == "fixture" else "RECORDED_LIVE_EVIDENCE_ONLY",
        "overall_goal_verdict": "NOT_ESTABLISHED_BY_OFFLINE_REDUCER",
        "source": document.get("source"), "experiment_started": document["experiment_started"],
        "window": window, "observation_issues": issues, "cadence_findings": findings,
        "cadence": {"successive_starts_observed": cadence_complete, "status": cadence_status, "confirmed_interval_over_600": over,
                    "adopted_jitter_tolerance_seconds": None, "jitter_added": False,
                    "cycle_rows": cycle_rows, "intervals": interval_rows,
                    "exact_interval_summary_seconds": summary([r["seconds"] for r in interval_rows if r["seconds"] is not None]),
                    "missing_cycles": missing, "duplicate_job_starts": duplicate_jobs, "unexpected_starts": unexpected,
                    "registration_or_schedule_used_as_actual_start": False},
        "stage_durations": durations, "stage_source_linkage_issues": final_linkage_issues,
        "stage_contract_issues": stage_contract_issues,
        "generation_handovers": handovers,
        "restarts": [timing(e) | {"details": e.get("details")} for e in events if e["kind"] == "node_restart"],
        "resumptions": [timing(e) | {"resumes_event_key": e.get("resumes_event_key")} for e in events if e["kind"] == "job_resumed"],
        "natural_wins": {"status": "MEASURED_WINDOW_RATE" if rate_complete else "UNDETERMINED",
                         "measurement_issues": sorted(set(rate_base_issues + (["INVALID_OR_UNPLACED_NATURAL_WIN"] if invalid_wins else []))),
                         "observed_selected_unique_count": n, "complete_count": n if rate_complete else None,
                         "observation_seconds": elapsed, "rate_per_second": n / elapsed if rate_complete and elapsed else None,
                         "estimated_mean_seconds_per_win": elapsed / n if rate_complete and n else None,
                         "target_mean_seconds": 600, "per_cycle": counts, "invalid_win_events": invalid_wins,
                         "zero_observed_is_not_proven_zero_when_incomplete": True,
                         "idle_or_losing_time_excluded_seconds": 0,
                         "long_term_target_attainment": "NOT_DEMONSTRATED",
                         "count_is_network_total_not_sum_of_node_copies": True},
        "final_intervals": {"status": "DIAGNOSTIC_ONLY", "maximum_600_seconds_requirement": False,
                            "intervals": final_intervals,
                            "exact_summary_seconds": summary([x["seconds"] for x in final_intervals if x["seconds"] is not None])},
        "excluded_events": excluded,
        "limitations": [
            "Offline input is evidence supplied by a collector; this tool does not authenticate nodes or signatures.",
            "Native clock, UTC, and monotonic elapsed time remain separate; no DAA-to-seconds conversion.",
            "Job registration, deterministic cycleStartMs, and first_seen samples are never exact job starts.",
            "Four-node selected-branch receipts and complete observation are required for a complete natural-win rate.",
            "Short observations do not demonstrate convergence to the long-term mean, 24-hour, or seven-day operation.",
            "No additional jitter tolerance and no maximum Final interval criterion.",
        ],
    }


def empty_event(run, node, key, kind, seq=0):
    return dict(run_id=run, node_id=node, kind=kind, event_key=key, observation_seq=seq,
                job_id=None, cycle=None, lease_id=None, generation=None, stream_id=None,
                utc=None, monotonic_ns=None, monotonic_domain=None, native_ms=None,
                scheduled_monotonic_ns=None, scheduled_native_ms=None, timestamp_basis="unavailable",
                selected_state="unknown", selection_checkpoint=None, api_status="missing", missing_data=[])


def import_probe(path):
    """Import only recorded RPC facts. Never fabricate stage success or a run window."""
    original = json.loads(Path(path).read_text())
    probe = original.get("records", {}).get("current-runtime-resident-probe.json", original)
    require(probe.get("schema") == "palw-600s-current-runtime-observer-probe-v1", "unsupported recorded probe schema")
    require(probe.get("readOnly") is True and len(probe.get("nodes", [])) == 4, "exact read-only four-node probe required")
    digest = sha256(path)
    run = "recorded-probe-" + digest[:16]
    nodes, events = [], []
    for i, row in enumerate(probe["nodes"]):
        node = "rpc-port-" + str(row["port"])
        nodes.append(node)
        event = empty_event(run, node, "probe-api-" + node, "api_status", i)
        error = row.get("residentStateError")
        event.update(utc=row.get("observedAtUtc"), timestamp_basis="first_seen",
                     api_status="unsupported" if error and "unknown view" in error.get("message", "") else
                     "error" if error else "available",
                     missing_data=["no_minimal_resident_native_view"] if error else ["no_multi_cycle_experiment"],
                     details={"request": row.get("request"), "error": error, "same_snapshot": row.get("sameSnapshot"),
                              "recorded_monotonic_call_start_seconds": row.get("monotonicStartSeconds"),
                              "recorded_monotonic_call_end_seconds": row.get("monotonicEndSeconds")})
        events.append(event)
    return dict(schema=SCHEMA, run_id=run, evidence_kind="live", experiment_started=False,
                expected_nodes=nodes, selection_checkpoint=None, schedule=[], handover_plans=[],
                source={"path": str(Path(path).resolve()), "sha256": digest, "schema": original.get("schema")},
                window={"closed": False, "clock_continuity_verified": False,
                        "monotonic_domain": None, "start_monotonic_ns": None, "end_monotonic_ns": None,
                        "start_utc": None, "end_utc": None, "native_start_ms": None, "native_end_ms": None,
                        "coverage_by_node": {n: False for n in nodes}},
                events=events)


def write_owned(path, value):
    path = Path(path).resolve()
    require(path.is_relative_to(ROOT), "output must remain within timing-analysis")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(value, encoding="utf-8")


def markdown(report):
    n, c, w = report["natural_wins"], report["cadence"], report["window"]
    def val(x):
        return "未取得／未判定" if x is None else str(x)
    lines = [
        "# 実開始間隔・世代引継ぎの集計結果", "",
        "**この集計器だけで実運転目標の達成を宣言しません。**", "",
        f"- 証拠区分: {report['evidence_scope']}",
        f"- 複数周期実験の開始: {report['experiment_started']}",
        f"- 実開始周期の判定: {c['status']}",
        f"- 自然当選率の判定: {n['status']}",
        f"- 実観測時間 T: {val(w['elapsed_seconds'])} 秒",
        f"- 選択枝で検証可能な一意の当選観測件数: {n['observed_selected_unique_count']}",
        f"- 完全な当選件数 N: {val(n['complete_count'])}",
        f"- N/T: {val(n['rate_per_second'])} 件/秒",
        f"- T/N: {val(n['estimated_mean_seconds_per_win'])} 秒/件", "",
        "欠損時の観測件数0は「自然当選0件を証明した」という意味ではありません。", "",
        "## 判定表", "",
        "| 項目 | 判定 |", "|---|---|",
        f"| 実開始間隔と600秒の比較（参考） | {c['status']} |",
        f"| 世代引継ぎ | {len(report['generation_handovers'])} 境界の記録 |",
        f"| 自然当選の短期率 | {n['status']} |",
        "| 自然当選平均600秒への長期収束 | 未実証 |",
        "| 開始周期の追加許容ジッタ | 追加なし・採択値未規定 |",
        "| Final間隔最大600秒 | 撤回済み。合否条件にしない |", "",
        "## 観測不足・拒否理由", "",
    ]
    lines += ["- " + issue for issue in report["observation_issues"]] or ["- なし"]
    lines += ["", "## 計測の境界", "",
              "Job事前登録のacceptedClockMsと予定のcycleStartMsを実推論開始へ代用しません。"
              "合意時計・UTC・単調時計を分離し、異なる単調時計domainを引きません。"
              "空振り・停止を観測時間から除外せず、reorgで外れた当選と4台の重複観測を除きます。"
              "旧世代の既存義務の継続と、新世代の機会に旧世代で新規開始する事象を区別します。", ""]
    return "\n".join(lines)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("--probe", action="store_true", help="import the existing read-only probe")
    parser.add_argument("--normalized-output", type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--markdown-output", type=Path)
    args = parser.parse_args(argv)
    try:
        document = import_probe(args.input) if args.probe else json.loads(args.input.read_text())
        report = analyze(document)
        if args.normalized_output:
            write_owned(args.normalized_output, json.dumps(document, ensure_ascii=False, indent=2) + "\n")
        write_owned(args.output, json.dumps(report, ensure_ascii=False, indent=2) + "\n")
        if args.markdown_output:
            write_owned(args.markdown_output, markdown(report))
        print(json.dumps({"output": str(args.output), "sha256": sha256(args.output),
                          "cadence": report["cadence"]["status"],
                          "natural_wins": report["natural_wins"]["status"],
                          "evidence_kind": report["evidence_kind"]}))
        return 0
    except (InputError, OSError, json.JSONDecodeError) as error:
        print(json.dumps({"status": "INPUT_REJECTED", "reason": str(error)}))
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
