#!/usr/bin/env python3
"""Batch isolated Mac regressions and observe a pinned four-node candidate.

regress runs offline suites. observe uses the native four-node observer.
measure normalizes stable worker logs. run executes all three checks.
Evidence is written to a fresh directory. A successful exit covers only the
named checks. This tool has no signing, deployment, or operator-identity role.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

DRILLS = Path(__file__).resolve().parent
ROOT = DRILLS.parent.parent
CONTROLLER = DRILLS / "isolated-resident-controller"
SUCCESSOR_OBSERVER = CONTROLLER / "acceptance" / "observe_successor_four.py"
SUITES = {
    "resident-controller": (CONTROLLER, ["test_controller_pure_v1", "test_owner0_reopen_lineage", "test_bounded_selected_history_v1", "test_remaining_owner_pending_v1", "test_replacement_operator_identity"]),
    "testnet-qualification": (DRILLS / "tests", ["test_testnet_rfc_qualification"]),
    "setup": (CONTROLLER / "setup", ["test_minimal_worker_setup_v1"]),
    "activation": (CONTROLLER / "activation", ["test_minimal_borsh_install_v1"]),
    "successor-recovery": (SUCCESSOR_OBSERVER.parent, ["test_observe_successor_four"]),
    "runtime-measurement": (CONTROLLER / "timing", ["test_occurrence_adapter", "test_timing_analysis"]),
    "paid-accounting": (DRILLS / "tests", [
        "test_paid_autonomous_four", "test_paid_inference_timing", "test_paid_award_evidence", "test_paid_ordinary_work",
        "test_paid_payment_age", "test_paid_retirement_funding", "test_paid_end_reply",
        "test_protected_receipt_payout", "test_moe3_ordinary_trade_readback",
    ]),
    "restart-recovery": (DRILLS / "tests", [
        "test_paid_live_material_cycles", "test_paid_mature_checkpoint",
        "test_paid_post_relay_resume", "test_paid_replay_publication_recovery",
        "test_fast_paid_restore", "test_verify_stopped_paid_launch",
        "test_pruned_retention_cycles", "test_g15_recovery_readback", "test_mac_candidate_validation",
    ]),
}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def source_commit():
    return subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True, timeout=10
    ).strip()


def source_clean():
    return not subprocess.check_output(
        ["git", "status", "--porcelain", "--untracked-files=all"], cwd=ROOT, timeout=30
    )


def suite_result(log_text, exit_code):
    # Bind the verdict to unittest's own run count. Output from test bodies
    # can also contain a line reading "OK".
    summaries = re.findall(r"^Ran (\d+) tests? in [^\n]+\n\s*\n(OK|FAILED)(?: \(([^\n]*)\))?$",
                           log_text, re.MULTILINE)
    if len(summaries) != 1:
        return 0, None, False
    count, verdict, details = summaries[0]
    skipped = re.search(r"(?:^|, )skipped=(\d+)(?:,|$)", details)
    return int(count), int(skipped[1]) if skipped else 0, exit_code == 0 and int(count) > 0 and verdict == "OK" and not details


def regress(suite, out):
    cwd, modules = SUITES[suite]
    log = out / (suite + ".log")
    command = [sys.executable, "-B", "-m", "unittest", "-v", *modules]
    if suite == "activation":
        # Run the harness with its network, subprocess, and fleet operation guards.
        command = [sys.executable, "-B", str(cwd / (modules[0] + ".py")),
                   "--out", str(out / "activation-receipt.json")]
    with log.open("xb") as stream:
        try:
            code = subprocess.run(command, cwd=cwd, stdout=stream, stderr=subprocess.STDOUT,
                                  timeout=600, check=False).returncode
        except subprocess.TimeoutExpired:
            code = 124
    result = log.read_text(errors="replace")
    count, skipped, passed = suite_result(result, code)
    return dict(suite=suite, modules=modules, testsRun=count, testsSkipped=skipped, exitCode=code, passed=passed,
                log=log.name, logSha256=digest(log))


def observe(config, out, commit):
    if config is None:
        return dict(status="NOT_OBSERVED", reason="Four-node observer configuration missing")
    # Use the same config bytes for preflight and observation.
    raw = config.read_bytes()
    cfg = json.loads(raw)
    if cfg["source"]["fullCommit"] != commit or Path(cfg["source"]["path"]).resolve() != ROOT:
        raise ValueError("observer configuration targets a different candidate source")
    fixed = out / "observer-config.json"
    with fixed.open("xb") as stream:
        stream.write(raw)
    stages = []
    for mode, required in (("preflight", "PREFLIGHT_PASSED"),
                           ("observe", "NATIVE_SUCCESSOR_ACCEPTANCE_PASSED")):
        directory = out / mode
        log = out / (mode + ".log")
        command = [sys.executable, "-B", str(SUCCESSOR_OBSERVER), mode,
                   "--config", str(fixed), "--out", str(directory)]
        with log.open("xb") as stream:
            code = subprocess.run(command, stdout=stream, stderr=subprocess.STDOUT,
                                  check=False).returncode
        summary = directory / "summary.json"
        record = json.loads(summary.read_bytes()) if summary.is_file() else {}
        stages.append(dict(stage=mode, exitCode=code, status=record.get("status"),
                           logSha256=digest(log), summarySha256=digest(summary) if record else None))
        if code or record.get("status") != required:
            return dict(status="INCOMPLETE", stages=stages)
    return dict(status="NATIVE_SUCCESSOR_ACCEPTANCE_PASSED", stages=stages,
                plannedRestarts=record["plannedRestartActions"])


def worker_timing_summary(diagnostics):
    phases_by_attempt = {}
    for row in diagnostics["local_attempt_durations"]:
        if (row["status"] == "MEASURED_LOCAL_ATTEMPT" and row["outcome"] == "ok"
                and row.get("identity_complete", True) and row["phase"] in ("job_worker", "inference")):
            key = (row["node_id"], row["session_id"], row["attempt_id"])
            phases_by_attempt.setdefault(key, set()).add(row["phase"])
    paired = sum(len(phases) == 2 for phases in phases_by_attempt.values())
    return dict(pairedLocalTimings=paired,
                localTimingComplete=bool(paired and not diagnostics["issues"]))


def measure(paths, run_id, out):
    if not paths:
        return dict(status="NOT_OBSERVED", reason="Stable worker event snapshots missing")
    # The adapter authenticates the event contract and reducer, rejects fixture
    # inputs marked as live, and keeps local execution distinct from acceptance.
    target = out / "worker-measurements"
    adapter = CONTROLLER / "timing" / "worker_event_adapter.py"
    cmd = [sys.executable, "-B", str(adapter), "--input", *map(str, paths),
           "--run-id", run_id, "--out", str(target), "--evidence-kind", "live"]
    log = out / "worker-measurements.log"
    with log.open("xb") as stream:
        code = subprocess.run(cmd, stdout=stream, stderr=subprocess.STDOUT,
                              timeout=300, check=False).returncode
    if code:
        return dict(status="REFUSED", exitCode=code, logSha256=digest(log))
    diagnostics = json.loads((target / "local-attempt-diagnostics.json").read_bytes())
    return dict(status="WORKER_LOGS_REDUCED", manifestSha256=digest(target / "manifest.json"),
                workerInstances=diagnostics["worker_instances"], issues=diagnostics["issues"],
                diagnosticStatus=diagnostics["status"], nativeAcceptanceClaimed=False,
                **worker_timing_summary(diagnostics))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("regress", "observe", "measure", "run"))
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--observer-config", type=Path)
    parser.add_argument("--worker-events", nargs="+", type=Path,
                        help="Stable complete worker JSONL snapshots belonging to --run-id")
    parser.add_argument("--run-id", help="Exact public run_id in the worker event records")
    args = parser.parse_args()
    if bool(args.worker_events) != bool(args.run_id):
        parser.error("--worker-events and --run-id must be supplied together")
    if args.worker_events and args.mode not in ("measure", "run"):
        parser.error("worker event inputs require measure or run")
    out = args.out.resolve()
    if out.is_relative_to(ROOT):
        parser.error("select a new evidence directory outside the candidate checkout")
    if args.observer_config:
        cfg = json.loads(args.observer_config.read_bytes())
        for node in cfg["nodes"]:
            protected = (Path(node["custodyRoot"]), Path(node["databaseLockFile"]).parent)
            if any(out.is_relative_to(path.resolve()) for path in protected):
                parser.error("evidence path would write to custody or node storage")
    out.mkdir(mode=0o700)
    head = source_commit()
    clean_start = source_clean()
    report = dict(mode=args.mode, sourceCommit=head, sourceTreeClean=clean_start, candidateQualified=False,
                  regressions=[], nativeObserver=dict(status="NOT_REQUESTED"),
                  workerMeasurement=dict(status="NOT_REQUESTED"))
    result = 1
    try:
        with ThreadPoolExecutor(max_workers=4) as pool:
            offline = ([pool.submit(regress, group, out) for group in SUITES]
                       if args.mode in ("regress", "run") else [])
            measurement = (pool.submit(measure, args.worker_events, args.run_id, out)
                           if args.mode in ("measure", "run") else None)
            if args.mode in ("observe", "run"):
                report["nativeObserver"] = observe(args.observer_config, out, head)
            report["regressions"] = [job.result() for job in offline]
            if measurement:
                report["workerMeasurement"] = measurement.result()
        clean_end = source_clean()
        report["sourceTreeClean"] = clean_start and clean_end
        if clean_start and not clean_end:
            raise ValueError("candidate checkout acquired changes during verification")
        if source_commit() != head:
            raise ValueError("candidate commit changed during verification")
        passed = all(row["passed"] for row in report["regressions"])
        status = report["nativeObserver"]["status"]
        measured = report["workerMeasurement"]["status"]
        if not passed or measured == "REFUSED":
            result = 1
        elif args.mode == "run" and not report["workerMeasurement"].get("localTimingComplete"):
            result = 3
        elif status in ("NOT_REQUESTED", "NATIVE_SUCCESSOR_ACCEPTANCE_PASSED") and measured in (
            "NOT_REQUESTED", "WORKER_LOGS_REDUCED"
        ):
            result = 0
        else:
            result = 3
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        report["error"] = str(error)
    report["exitCode"] = result
    with (out / "result.json").open("x") as stream:
        json.dump(report, stream, indent=2)
        stream.write("\n")
    print(out / "result.json")
    return result


if __name__ == "__main__":
    raise SystemExit(main())
