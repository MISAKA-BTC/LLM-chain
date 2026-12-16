"""Run the offline T12 audit and drill regressions for a single recorded intake.

Use cryptography with ChaCha20 and ML-DSA-87 support for fork41 and parent46.
python3 -B scripts/ops/testnet12_feedback_regression.py /path/to/evidence >new.json 2>new.log

Use a fresh process so unittest decorators see the fixture paths before import.
No network access, publication, acknowledgement, build or node command is needed.
"""
import argparse
from contextlib import redirect_stdout
import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import unittest

from testnet12_audit_intake import history, ids

ROOT = Path(__file__).resolve().parents[2]


def inputs(root):
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=ROOT).strip()

    with (root / "inbox/intake.lock").open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_SH)
        current, _, known, reviewed, pending = history(root / "inbox")
    if not current:
        raise ValueError("missing audit snapshot")
    tip = (reviewed + pending)[-1]
    return dict(sourceCommit=git("rev-parse", "HEAD").decode("ascii"),
                tree=git("rev-parse", "HEAD^{tree}").decode("ascii"),
                dirty=bool(git("status", "--porcelain", "--untracked-files=normal")),
                snapshot=tip, currentIds=sorted(ids(current["files"])), trackedIds=sorted(known),
                pendingReview=pending)


def run_suite(path):
    modules = sorted(p.stem for p in path.glob("test_testnet12_*.py"))
    if path.name == "ops":
        modules.extend(("test_smol_admission_carriers", "test_smol_proposal_funding", "test_smol_fee_budget", "test_review_smol_committee_terms"))
    if path.name == "tests":
        # The operator and its safety checks predate the test_testnet12_ prefix.
        # Include them in every recorded intake so a green run covers shutdown too.
        modules.extend(("test_palw_peer_history", "test_palw_fleet_pin", "test_paid_inference_timing", "test_testnet_rfc_qualification",
                        "test_paid_autonomous_four", "test_paid_model_admission_fleet", "test_paid_model_settlement",
                        "test_paid_cycle_capacity", "test_tb1_anchor_history", "test_gc2_conditional_four",
                        "test_gc2_rolling_genesis", "test_paid_fleet_cadence", "test_paid_fleet_slots"))
    elif path.name == "timing":
        modules.extend(("test_timing_analysis", "test_occurrence_adapter"))
    sys.path.insert(0, str(path))
    suite = unittest.TestLoader().loadTestsFromNames(modules)
    started = time.monotonic_ns()
    with redirect_stdout(sys.stderr):
        result = unittest.TextTestRunner(stream=sys.stderr, verbosity=2).run(suite)
    complete = (result.testsRun > 0 and result.wasSuccessful() and not result.skipped
                and not result.expectedFailures and not result.unexpectedSuccesses)
    return dict(modules=modules, ran=result.testsRun, elapsedNs=time.monotonic_ns() - started, complete=complete,
                failed=[str(test) for test, _ in result.failures + result.errors],
                skipped=[str(test) for test, _ in result.skipped],
                expectedFailures=[str(test) for test, _ in result.expectedFailures],
                unexpectedSuccesses=[str(test) for test in result.unexpectedSuccesses])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("evidence", type=Path)
    root = parser.parse_args().evidence.resolve(strict=True)
    os.environ.update(T12_EPOCH_ROOT=str(root), T12_AGE_ROOT=str(root), T12_BALANCES33=str(root / "balances33"))
    before = inputs(root)
    groups = ("ops", "drills/tests", "drills/isolated-resident-controller/timing")
    suites = {name: run_suite(ROOT / "scripts" / name) for name in groups}
    after = inputs(root)
    ok = before == after and not before["dirty"] and all(row["complete"] for row in suites.values())
    print(json.dumps(dict(diagnosticOnly=True, issuesAssessed=False, offlineRegressionPassed=ok,
                          before=before, after=after, suites=suites,
                          pinnedEvidence=["balances33", "age34", "fees-03.txt", "exec24", "epoch25",
                                          "epoch35", "epoch36", "epoch37", "epoch38", "deferred39", "gaps28", "window40", "fork41", "sync42", "accrual43", "natural44", "clock45", "parent46", "market47", "dag12/evm2-check.json",
                                          "duties48", "replay49", "window50", "branch51", "census52", "join53", "join53-extra",
                                          "receipt54", "ledger54", "pq54more", "resume31", "restore56", "restore-mac-03.sha256", "restore-mac-04.sha256", "window58", "draw62", "retain64", "predict65", "role66", "quality67", "copies68", "span69", "span70", "window71", "clocks72", "span73", "span74", "span75", "cadence76", "gc77", "prune78", "recovery22/verified.json"]), sort_keys=True))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
