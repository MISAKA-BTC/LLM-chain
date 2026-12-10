#!/opt/homebrew/bin/python3
"""Fixed private artifacts from this integrated freeze and actual native receipts.
No compiler/test runner, signing, node lifecycle or activation authority is implemented.
The probe mode invokes only the existing pinned CLI12 script. Preparation/import is inert.
"""
from __future__ import annotations
import argparse
from collections import Counter
from contextlib import ExitStack
from datetime import datetime, timezone
import copy
import fcntl
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import signal
import stat
import subprocess
import sys

sys.dont_write_bytecode = True
ROOT = Path("/Users/wata/Downloads/palw-testnet-work")
EV = ROOT / "rdc-c462-completion-evidence-20261210"
SOURCE = ROOT / "rdc-wip-c462-merge"
CACHE = ROOT / "mac-devnet-2b67d21d6/target"
LIVE = ROOT / "t12-candidate-88501446/rdc-p2-live-blue3710"
OLD = LIVE / "release-followup-20261209/plan6-native-validation"
FIXTURE = OLD / "postfinal-preflight-build-20261209/owner-rejection-regression-prep-20261210/fixture-held5565"
PROBE = OLD / "postfinal-preflight-build-20261209/cli-owner-preflight-prep-20261210/cli_owner_preflight_probe.py"
PROBE_PLAN = PROBE.parent / "probe-plan.json"
BASE_METADATA = OLD / "fixed-postfinal-4a8c8821b579/paid-devnet-metadata.json"
OLD_HELPER = ROOT / "rdc-same-claim-settlement-20261210/prepare_fixed_candidate.py"
RUNNER = EV / "run_integrated_baseline.py"
RESOLVER = EV / "regression-successor-final-20261210/resolve_native_candidates.py"
PLAN = RESOLVER.parent / "candidate-selection-plan.json"
CONTROLLER = EV / "run_cargo_serial.py"
FLOOR = 24719239750
FEATURES = "kaspad/private-integration-clock,kaspad/evm,misaka-cli/paid-devnet"
PACKAGES = ["-p", "kaspa-consensus-core", "-p", "kaspa-consensus", "-p", "kaspad",
            "-p", "misaka-cli", "-p", "misaka-palw-remote", "-p", "misaka-palw-sdk",
            "-p", "kaspa-rpc-service", "-p", "kaspa-pq-validator-core"]
EXPECTED_ARGV = {
    "check": ["check", "--keep-going", "--tests", "--locked", "--offline", "-j2", *PACKAGES, "--features", FEATURES],
    "testCompile": ["test", "--locked", "--offline", "--no-run", "-j2", *PACKAGES,
                    "--lib", "--bin", "misaka", "--features", FEATURES, "--message-format=json-render-diagnostics"],
    "build": ["build", "--locked", "--offline", "-j2", "-p", "kaspad", "--bin", "misaka-rfc12-private-node",
              "-p", "misaka-cli", "--bin", "misaka", "--features", FEATURES, "--timings"],
}
PINS = {
    OLD_HELPER: "e0732230027344f5778a46f7f91c679080c8657b138f32986f537d7344cf33d4",
    RUNNER: "877faa750a713755cf0ea3c2d2c7784056fb6b94d53911d31d31eb419e5c4b94",
    RESOLVER: "9ca1490136e417f48e04ff220bf954b7887ef254f56df887938ba6363bf4dfcd",
    PLAN: "cca989dd08189a993f906647492d28f7621b76a15bf1acdd00dcffccf29d2766",
    CONTROLLER: "f5e5b2717399c46810f0d07a94f049115aefc6421502b0b6ca659eb2a44abe67",
    PROBE: "d6df4a70196f596262d0d72dedeafea93512061ac40a6a6641183152e1f54ab1",
    PROBE_PLAN: "5ce08bac30252f6bf36077df5edbe7ce16a25f1281484bfbb77eb42cb8c94ae5",
    BASE_METADATA: "449d25fb2620883bdb7b588cada4209cd070058ea2d81f22534d2e130d7ce2bf",
    FIXTURE / "fixture-manifest.json": "5376134f70099439a2ac8d4d516ff8410d27c3f51f3a096cf1269b940422ca04",
}
OWNER_NAMES = (
    "canonical_owner_controlled_native_output_passes",
    "treasury_custody_does_not_authorize_a_different_registered_bond_owner",
    "legacy_unkeyed_key_id_is_not_a_native_owner_address",
    "noncanonical_script_does_not_authorize_the_owner_payload",
    "malformed_registered_owner_is_not_classified_as_a_carrier_custody_refusal",
    "missing_history_resources_and_lookalike_errors_remain_fail_closed",
    "p2_public_three_carriers_reach_typed_owner_refusal_without_state_change",
    "p2_public_missing_history_is_retryable_and_not_owner_refusal",
    "p2_public_spent_or_underfunded_backing_is_not_owner_refusal",
    "p2_public_zero_fee_or_changed_consent_is_not_owner_refusal",
    "p2_public_signed_window_boundary_is_not_reclassified_as_owner_refusal",
)

def need(ok, reason):
    if not ok:
        raise RuntimeError(reason)

def sha(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()

def load(path):
    return json.loads(Path(path).read_bytes())

def ref(path):
    return {"path": str(path), "sha256": sha(path)}

def checked(item):
    need(isinstance(item, dict) and set(item) == {"path", "sha256"}, "exact path/SHA256 reference required")
    path = Path(item["path"])
    need(path.is_absolute() and path.is_file() and not path.is_symlink()
         and path.resolve(strict=True) == path, "noncanonical file reference")
    need(re.fullmatch(r"[0-9a-f]{64}", item["sha256"]) is not None
         and sha(path) == item["sha256"], "reference changed: " + str(path))
    return path

def import_pinned(name, path):
    checked({"path": str(path), "sha256": PINS[path]})
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

def dependencies():
    for path, digest in PINS.items():
        checked({"path": str(path), "sha256": digest})
    return (import_pinned("integrated_fixed_copy", OLD_HELPER),
            import_pinned("integrated_fixed_runner", RUNNER),
            import_pinned("integrated_fixed_resolver", RESOLVER),
            import_pinned("integrated_fixed_cli_probe", PROBE))

def save(path, value):
    with Path(path).open("x") as stream:
        json.dump(value, stream, indent=2, sort_keys=True)
        stream.write("\n")
        stream.flush()
        os.fsync(stream.fileno())
    return ref(path)

def new_directory(path):
    need(path.is_absolute() and path.parent.resolve(strict=True) == EV
         and not path.exists() and not path.is_symlink(), "new direct evidence child directory required")
    path.mkdir(mode=0o700)

def disk_guard(extra=0):
    need(shutil.disk_usage(EV).free >= FLOOR + extra, "retained disk floor insufficient")

def git(*args):
    return subprocess.check_output(
        ["git", "--no-optional-locks", "-c", "core.fsmonitor=false", "-C", str(SOURCE), *args], text=True
    ).strip()

def input_spec(item):
    spec = load(checked(item))
    need(set(spec) == {"schema", "head", "snapshot", "cargoGates", "regressionSummary",
                       "artifacts", "fixedDirectory"}, "input fields differ")
    need(spec["schema"] == "integrated-fixed-inputs-v1" and re.fullmatch(r"[0-9a-f]{40}", spec["head"]),
         "explicit integrated candidate identity required")
    need(set(spec["cargoGates"]) == set(EXPECTED_ARGV) and set(spec["artifacts"]) == {"node", "cli"},
         "three completed Cargo gates and two exact artifacts required")
    fixed = Path(spec["fixedDirectory"])
    need(fixed.is_absolute() and fixed.parent.resolve(strict=True) == EV
         and fixed.name.startswith("fixed-" + spec["head"][:12]) and not fixed.is_symlink(),
         "fixed directory must name this candidate in current evidence")
    return spec

def snapshot_state(spec, runner):
    snapshot = load(checked(spec["snapshot"]))
    need(snapshot["source"] == str(SOURCE) and snapshot["head"] == spec["head"]
         and snapshot["targetCache"] == str(CACHE), "snapshot source/head/cache differs")
    manifest_ref = {"path": snapshot["manifest"], "sha256": snapshot["manifestSha256"]}
    manifest = load(checked(manifest_ref))
    need(git("rev-parse", "HEAD") == spec["head"] and not git("status", "--porcelain"),
         "candidate source is not the clean frozen HEAD")
    actual = runner.inventory(SOURCE)
    need(actual == manifest and runner.code_digest(actual) == snapshot["sourceDigest"],
         "complete current source differs from snapshot")
    plan = load(PLAN)
    need(plan["source"] == str(SOURCE) and plan["sourceHeadAtPreparation"] == spec["head"]
         and plan["sourceFreeze"] == {
             "head": spec["head"], "inputCount": len(manifest), "manifest": snapshot["manifest"],
             "manifestSha256": snapshot["manifestSha256"], "sourceDigest": snapshot["sourceDigest"]},
         "final selection is not this complete source freeze")
    for name, digest in plan["sourceInputs"].items():
        need(manifest.get(name) == digest, "selected source differs from compiled manifest: " + name)
    return snapshot, manifest_ref, plan

def native_fixture():
    manifest = FIXTURE / "fixture-manifest.json"
    fixture = load(checked({"path": str(manifest), "sha256": PINS[manifest]}))
    for name, digest in fixture["files"].items():
        path = checked({"path": str(FIXTURE / name), "sha256": digest})
        need(path.is_relative_to(FIXTURE), "fixture path escapes original directory")
    return {"directory": str(FIXTURE), "manifest": str(manifest),
            "manifestSha256": PINS[manifest], "files": fixture["files"]}

def cargo_gate(spec, kind, snapshot, fixture):
    refs = spec["cargoGates"][kind]
    need(set(refs) == {"record", "result", "log"}, "complete pinned Cargo gate required")
    record_path, result_path, log_path = [checked(refs[key]) for key in ("record", "result", "log")]
    need(record_path.parent == EV and record_path.name.startswith("cargo-")
         and result_path == record_path.with_suffix(".result.json")
         and log_path == record_path.with_suffix(".log"), "Cargo evidence paths differ")
    record, result = load(record_path), load(result_path)
    need(record["argv"] == ["/Users/wata/.cargo/bin/cargo", *EXPECTED_ARGV[kind]],
         "Cargo targets/features/options differ: " + kind)
    need(record["head"] == spec["head"] and record["source"] == str(SOURCE)
         and record["sourceDigest"] == snapshot["sourceDigest"]
         and record["allInputManifest"] == snapshot["manifest"]
         and record["allInputManifestSha256"] == snapshot["manifestSha256"],
         "Cargo source pin differs: " + kind)
    need(record["controllerSha256"] == PINS[CONTROLLER], "only the corrected serial controller is allowed")
    env = record["buildEnvironment"]
    need(env["RUSTY_KASPA_EXPECTED_COMMIT"] == spec["head"] and env["CARGO_TARGET_DIR"] == str(CACHE)
         and env["CARGO_INCREMENTAL"] == env["CARGO_PROFILE_DEV_DEBUG"] == env["CARGO_PROFILE_TEST_DEBUG"] == "0"
         and env["RUST_MIN_STACK"] == str(64 << 20)
         and not any(env.get(key) for key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET", "RUSTC_WRAPPER")),
         "Cargo environment differs")
    need(result["exit"] == 0 and result["headUnchanged"] is True and result["changedSources"] == []
         and result["diskGuardStopped"] is False and result["nativeFixtureUnchanged"] is True
         and result["logSha256"] == refs["log"]["sha256"], "Cargo gate incomplete/failed: " + kind)
    need(record.get("minFreeBytes") == result.get("minFreeBytes") == FLOOR, "Cargo disk floor changed")
    if kind == "testCompile" or record.get("nativeFixture") is not None:
        need(record.get("nativeFixture") == fixture
             and env.get("MISAKA_P2_OWNER_FIXTURE_DIR") == str(FIXTURE), "native fixture binding differs")
    else:
        need(env.get("MISAKA_P2_OWNER_FIXTURE_DIR") is None, "unrecorded fixture environment")
    return {"references": refs, "record": record, "result": result}

def verify_row(row, target, expected_label, selected, ignored, threads, programs, output, head, runner):
    raw = {key: value for key, value in row.items() if key != "target"}
    receipt_path = checked(ref(output / (expected_label + ".json")))
    need(load(receipt_path) == raw and row.get("target") == target and row["label"] == expected_label,
         "native summary does not equal its execution receipt")
    program = programs[target]
    need(row["source"] == str(SOURCE) and row["head"] == head
         and row["argv"] == [program["executable"], "--exact", "--test-threads=" + str(threads), *selected]
         and row["selected"] == selected and row["selectedCount"] == len(selected),
         "native exact command/selection/source differs")
    need(row["binarySha256Before"] == row["binarySha256After"] == program["binarySha256"]
         and row["binaryUnchanged"] is True and row["diskGuardStopped"] is False
         and row["minFreeBytes"] >= FLOOR and "error" not in row, "native execution guard failed")
    for key in ("log", "resources"):
        path = checked({"path": row[key], "sha256": row[key + "Sha256"]})
        need(path == output / (expected_label + (".log" if key == "log" else ".resources.jsonl")),
             "native evidence path differs")
    text = Path(row["log"]).read_text()
    parsed = runner.parse_test_log(text, selected, ignored)
    need(all(row.get(key) == value for key, value in parsed.items()), "native parsed fields differ from actual log")
    need(parsed["observedCount"] == len(selected) and not any(parsed[key] for key in
         ("missingNames", "unexpectedNames", "duplicateNames"))
         and parsed["ignoredNames"] == sorted(ignored)
         and parsed["passed"] + parsed["failed"] + parsed["ignored"] == len(selected),
         "native coverage incomplete/duplicated/ignored")
    statuses = re.findall(r"^test (\S+)(?: - should panic)? \.\.\. (ok|ignored|FAILED)", text, re.M)
    need(Counter(name for name, _ in statuses) == Counter(selected), "actual native names differ")
    totals = Counter(status for _, status in statuses)
    need((parsed["passed"], parsed["failed"], parsed["ignored"]) ==
         (totals["ok"], totals["FAILED"], totals["ignored"]), "actual native status counts differ")
    failed = parsed["failed"] > 0
    need(row["exit"] == (101 if failed else 0) and row["ok"] is (not failed)
         and parsed["namesAndCountsValid"] is (not failed), "native result/exit differs from failures")
    return {(target, name): {"status": status, "receipt": ref(receipt_path)}
            for name, status in statuses}

def classify_statuses(statuses, known, owner_full_names):
    failures = sorted((target, name) for (target, name), value in statuses.items() if value["status"] == "FAILED")
    need(set(failures) <= set(known), "unexpected native failure; fixed candidate is blocked")
    need(len(owner_full_names) == len(set(owner_full_names)) == 11, "exact owner11 scope missing")
    owners = []
    for full in owner_full_names:
        value = statuses.get(("kaspa_consensus_core", full))
        need(value is not None and value["status"] == "ok", "native owner test did not pass: " + full)
        owners.append({"fullName": full, "status": "ok", "receipt": value["receipt"]})
    return {"allSelectedNativeTestsPassed": not failures,
            "actualFailedTests": [{"target": target, "fullName": name} for target, name in failures],
            "knownPublicFailureCause": "Not inferred; these are actual failures of the named tests in this candidate.",
            "publicReleaseQualified": False, "owner11": owners}

def regression_gate(spec, snapshot, plan, compile_gate, fixture, runner, resolver):
    summary_path = checked(spec["regressionSummary"])
    output = summary_path.parent
    need(summary_path.name == "summary.json" and output.parent == EV, "new integrated runner output required")
    summary = load(summary_path)
    need(summary["schema"] == "frozen-native-regression-receipt-v1"
         and summary["runner"] == str(RUNNER) and summary["runnerSha256"] == PINS[RUNNER]
         and summary["head"] == spec["head"] and summary["source"] == str(SOURCE)
         and summary["sourceDigest"] == snapshot["sourceDigest"], "native summary identity differs")
    need(not any(key in summary for key in ("error", "finalVerificationError"))
         and all(summary[key] is True for key in ("sourceUnchanged", "pinnedFilesUnchanged", "binariesUnchanged"))
         and summary["changedSources"] == [] and summary["sourceHeadAfter"] == spec["head"]
         and summary["nativeFixture"] == fixture and summary.get("completedAtUtc"),
         "native suite did not complete its final guards")
    for path, digest in summary["pinnedFiles"].items():
        checked({"path": path, "sha256": digest})
    args = summary["arguments"]
    need(args["source"] == str(SOURCE) and args["head"] == spec["head"] and args["out"] == str(output)
         and args["manifest"] == snapshot["manifest"] and args["manifest_sha256"] == snapshot["manifestSha256"]
         and args["candidate_plan"] == str(PLAN) and args["candidate_plan_sha256"] == PINS[PLAN]
         and args["candidate_resolver"] == str(RESOLVER) and args["candidate_resolver_sha256"] == PINS[RESOLVER]
         and args["native_fixture_dir"] == str(FIXTURE) and args["min_free_bytes"] >= FLOOR,
         "native runner inputs differ")
    for key in ("record", "result", "log"):
        item = compile_gate["references"][key]
        need(args["compile_" + key] == item["path"] and args["compile_" + key + "_sha256"] == item["sha256"],
             "native runner used another no-run gate")
    preserved = {Path(row["preserved"]).name: row for row in plan["preservedHistoricalInputs"]}
    def historical(name):
        item = preserved[name]
        return load(checked({"path": item["preserved"], "sha256": item["sha256"]}))
    baseline = historical("historical-selection-1257.json")
    supplemental = historical("historical-supplemental-108.json")
    old_resolved = historical("historical-supplemental-resolved.json")
    need(args["selection_plan"] == preserved["historical-selection-1257.json"]["preserved"]
         and args["selection_plan_sha256"] == preserved["historical-selection-1257.json"]["sha256"],
         "historical baseline pin differs")
    groups = {group["target"]: group for group in baseline["groups"]}
    need(len(groups) == len(baseline["groups"]) == 9 and set(groups) == set(resolver.TARGETS)
         and sum(len(g["unionSelected"]) for g in groups.values()) == 1257
         and sum(len(g["baselineIgnoredNames"]) for g in groups.values()) == 9
         and len(supplemental["selectors"]) == len(old_resolved["resolutions"]) == 108,
         "historical 1257/108/ignored9 scope changed")
    programs = runner.parse_artifacts(compile_gate["references"]["log"]["path"], groups, SOURCE, CACHE)
    need(summary["artifacts"] == programs
         and summary["binariesAfter"] == {name: program["binarySha256"] for name, program in programs.items()},
         "actual no-run artifacts differ from executed native suite")
    preflight = load(output / "preflight.json")
    need(preflight["preflightOk"] is True and preflight["arguments"] == args
         and preflight["artifacts"] == programs and preflight["nativeFixture"] == fixture
         and preflight["sourceDigest"] == snapshot["sourceDigest"], "native preflight differs")
    registries = {}
    for target in resolver.TARGETS:
        item = load(output / (target + "-list.json"))
        need(item["argv"] == [programs[target]["executable"], "--list"] and item["ok"] is True
             and item["exit"] == 0 and item["diskGuardStopped"] is False and item["binaryUnchanged"] is True
             and item["head"] == spec["head"] and item["source"] == str(SOURCE)
             and item["binarySha256Before"] == item["binarySha256After"] == programs[target]["binarySha256"],
             "actual native --list receipt differs")
        log = checked({"path": item["log"], "sha256": item["logSha256"]})
        need(log == output / (target + "-list.log"), "native list path escaped output")
        registries[target] = resolver.parse_native_registry(log.read_text(), target)
    resolution_ref = summary["supplementalSelection"]
    resolved_path = checked({"path": resolution_ref["path"], "sha256": resolution_ref["sha256"]})
    need(resolved_path == output / "supplemental-resolved-selection.json", "resolution path differs")
    resolved = load(resolved_path)
    need(resolved["state"] == "RESOLVED_FROM_NATIVE_LISTS_NOT_EXECUTED" and resolved["executed"] is False
         and resolved["passed"] is None and resolved["appliedDeltas"] == []
         and resolved["plan"] == str(PLAN) and resolved["planSha256"] == PINS[PLAN]
         and resolved["head"] == spec["head"] and resolved["source"] == str(SOURCE)
         and resolved["sourceDigest"] == snapshot["sourceDigest"] and resolved["sourceFreeze"] == plan["sourceFreeze"]
         and resolved["effectiveSourceInputs"] == plan["sourceInputs"]
         and resolved["requiredSourceScopes"] == plan["requiredSourceScopes"], "final resolution differs")
    for path, digest in resolved["pinnedFiles"].items():
        checked({"path": path, "sha256": digest})
    need(resolved["pinnedFiles"].get(str(output / "preflight.json")) == sha(output / "preflight.json"),
         "resolution is not bound to actual preflight")
    sr = [dict(row, fullName=resolver.resolve_one(row["target"], row["suffix"], registries[row["target"]]))
          for row in supplemental["selectors"]]
    cr = [dict(row, fullName=resolver.resolve_one(row["target"], row["suffix"], registries[row["target"]]))
          for row in plan["selectors"]]
    need(resolved["supplementalResolutions"] == sr and resolved["candidateResolutions"] == cr
         and [r["fullName"] for r in sr] == [r["fullName"] for r in old_resolved["resolutions"]],
         "historical/current selections differ from native registries")
    rg = {g["target"]: g for g in resolved["groups"]}
    need(len(rg) == len(resolved["groups"]) == 9 and set(rg) == set(groups), "resolved target set differs")
    expected_additional = {}
    expected_union = set()
    for target, group in groups.items():
        old = set(group["unionSelected"])
        supplements = {r["fullName"] for r in sr if r["target"] == target}
        candidates = {r["fullName"] for r in cr if r["target"] == target}
        union, additional = sorted(old | supplements | candidates), sorted((supplements | candidates) - old)
        need(rg[target]["historicalExactNames"] == sorted(old)
             and rg[target]["historicalSupplementalExactNames"] == sorted(supplements)
             and rg[target]["candidateExactNames"] == sorted(candidates)
             and rg[target]["requiredUnionExactNames"] == union
             and rg[target]["additionalExactNames"] == additional
             and rg[target]["expectedIgnoredHistorical"] == sorted(group["baselineIgnoredNames"])
             and rg[target]["expectedIgnoredAdditional"] == [], "native union scope differs")
        expected_union.update((target, name) for name in union)
        if additional:
            expected_additional[target] = additional
    resolver.validate_known_failures(resolved["groups"])
    need(resolved["historicalBaselineCount"] == 1257 and resolved["historicalSupplementalSelectorCount"] == 108
         and resolved["historicalIgnoredCount"] == 9 and resolved["requiredUniqueCount"] == len(expected_union)
         and resolved["additionalUniqueCount"] == len(expected_union) - 1257,
         "resolved totals differ")
    expected = []
    for target, group in groups.items():
        expected.append(("groups", target, target + "-baseline", group["baselineSelected"], group["baselineIgnoredNames"], 2))
        expected.extend(("newTests", target, target + "-new-" + str(n).zfill(2), [name], [], 1)
                        for n, name in enumerate(group["newSelected"], 1))
    expected.extend(("supplementalTests", target, target + "-supplemental", names, [], 2)
                    for target, names in expected_additional.items())
    rows = {}
    for key in ("groups", "newTests", "supplementalTests"):
        for row in summary[key]:
            need((key, row["label"]) not in rows, "duplicate native receipt")
            rows[(key, row["label"])] = row
    need(set(rows) == {(key, label) for key, _, label, _, _, _ in expected}, "native execution set incomplete")
    for collection, totals_key in (("groups", "baselineTotals"), ("newTests", "newTotals"),
                                  ("supplementalTests", "supplementalTotals")):
        phase_totals = {key: sum(row[key] for row in summary[collection]) for key in ("passed", "failed", "ignored")}
        need(summary[totals_key] == phase_totals, "native phase totals contradict receipts")
    need(summary["uniqueUnionTotals"] == {key: summary["baselineTotals"][key] + summary["newTotals"][key]
         for key in ("passed", "failed", "ignored")}, "historical native totals contradict receipts")
    statuses = {}
    for key, target, label, selected, ignored, threads in expected:
        observed = verify_row(rows[(key, label)], target, label, selected, ignored, threads, programs, output, spec["head"], runner)
        need(not set(statuses).intersection(observed), "same target/test executed as duplicate coverage")
        statuses.update(observed)
    need(set(statuses) == expected_union, "native union was not fully executed")
    totals = Counter(value["status"] for value in statuses.values())
    actual_totals = {"passed": totals["ok"], "failed": totals["FAILED"], "ignored": totals["ignored"]}
    need(totals["ignored"] == 9 and summary["integratedUnionTotals"] == actual_totals
         and summary["integratedDistinctSelectedCount"] == len(expected_union)
         and summary["distinctSelectedCount"] == 1257 and summary["ok"] is (not totals["FAILED"]),
         "native integrated result is inconsistent")
    known = {(row["target"], row["fullName"]) for row in plan["knownHistoricalFailures"]}
    owner = [row["fullName"] for row in sr if row["target"] == "kaspa_consensus_core"
             and row["fullName"].split("::")[-1] in OWNER_NAMES]
    verdict = classify_statuses(statuses, known, owner)
    verdict.update({"summary": spec["regressionSummary"], "resolution": ref(resolved_path),
                    "historicalBaselineCount": 1257, "historicalSupplementalSelectors": 108,
                    "historicalIgnoredCount": 9, "executedDistinctCount": len(expected_union),
                    "actualTotals": actual_totals})
    return verdict


def static_metadata_inputs():
    plan = load(PROBE_PLAN)
    protected = {row["path"]: row["sha256"] for row in plan["protectedInputs"]}
    paid, isolated = plan["paidProfile"], plan["isolatedProfileFlags"]
    need(len(paid) == 3 and len(isolated) == 3 and isolated[0] == "--gc2-isolated-profile",
         "fixed legacy paid/P2 argument shape differs")
    for name in (paid[0], paid[2], isolated[1]):
        checked({"path": name, "sha256": protected[name]})
    need(protected[paid[0]] == paid[1] and protected[isolated[1]] == isolated[2],
         "legacy profile content pins differ")
    return paid, isolated

def metadata(node, cli, head):
    paid, isolated = static_metadata_inputs()
    argv = [str(node), "--print-paid-devnet-genesis", "devnet-1", *paid, *isolated]
    env = {key: value for key, value in os.environ.items()
           if not key.startswith("MISAKA_") and key != "KASPA_TEST_CLOCK_ISOLATED"}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    printed = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, text=True, env=env, timeout=60)
    need(printed.returncode == 0, "new fixed node metadata invocation failed")
    actual = json.loads(printed.stdout)
    expected = copy.deepcopy(load(BASE_METADATA))
    expected["build"]["sourceCommit"] = head
    # The current source conditionally inserts minimalGc2Activation and
    # prospectiveCapacity only when their explicit inputs are supplied. This
    # legacy metadata invocation supplies neither. No fields are deleted/ignored.
    need(actual == expected, "node legacy metadata differs; review any new field instead of ignoring it")
    version = subprocess.run([str(cli), "--version"], stdin=subprocess.DEVNULL, capture_output=True,
                             text=True, env=env, timeout=20)
    need(version.returncode == 0 and version.stdout.strip().split()[-1:] == [head],
         "CLI does not report the new full embedded commit")
    return {"nodeArgv": argv, "nodeMetadata": actual, "nodeStderr": printed.stderr,
            "cliVersion": version.stdout.strip(), "cliStderr": version.stderr,
            "scope": "Exact legacy paid isolated P2 compatibility only. No MinimalGC2 runtime activation selected."}

def preflight(spec, runner, resolver):
    disk_guard()
    snapshot, manifest, plan = snapshot_state(spec, runner)
    fixture = native_fixture()
    gates = {name: cargo_gate(spec, name, snapshot, fixture) for name in EXPECTED_ARGV}
    native = regression_gate(spec, snapshot, plan, gates["testCompile"], fixture, runner, resolver)
    artifacts = {}
    for key, name in (("node", "misaka-rfc12-private-node"), ("cli", "misaka")):
        path = checked(spec["artifacts"][key])
        need(path == CACHE / "debug" / name and os.access(path, os.X_OK), "unexpected build artifact path")
        artifacts[key] = spec["artifacts"][key]
    observed = metadata(Path(artifacts["node"]["path"]), Path(artifacts["cli"]["path"]), spec["head"])
    need(snapshot_state(spec, runner)[0] == snapshot, "source changed during artifact metadata review")
    return {"head": spec["head"], "source": str(SOURCE), "sourceDigest": snapshot["sourceDigest"],
            "snapshot": spec["snapshot"], "manifest": manifest, "cargoGates": spec["cargoGates"],
            "regression": native, "artifacts": artifacts, "metadata": observed,
            "fixedDirectory": spec["fixedDirectory"], "nativeFixture": fixture,
            "dependencies": {str(path): digest for path, digest in PINS.items()},
            "sourceClean": True, "runtimeActivationValidated": False, "sameFourAutonomousProof": "NOT_PERFORMED"}

def locked(runner):
    stack = ExitStack()
    try:
        for path in (CACHE / ".palw-native-validation.lock", LIVE / "r13-operations/fleet.lock"):
            need(path.is_file() and not path.is_symlink(), "existing validation/fleet lock required")
            handle = stack.enter_context(path.open("r"))
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        runner.no_compilers()
        return stack
    except BaseException:
        stack.close()
        raise

def fixed_artifacts(pending, spec):
    fixed = Path(spec["fixedDirectory"])
    need(pending["schema"] == "integrated-fixed-copy-v1"
         and pending["state"] == "FIXED_ARTIFACTS_COPIED_CLI12_PENDING"
         and pending["fixedDirectory"] == str(fixed) and pending["head"] == spec["head"]
         and pending["helper"] == ref(Path(__file__).resolve()),
         "fixed copy is not this reviewed helper/candidate")
    for key, name in (("node", "misaka-rfc12-private-node"), ("cli", "misaka")):
        path = checked(pending["artifacts"][key])
        need(path == fixed / name and pending["artifacts"][key]["sha256"] == spec["artifacts"][key]["sha256"]
             and stat.S_IMODE(path.stat().st_mode) == 0o555
             and path.stat().st_ino != Path(spec["artifacts"][key]["path"]).stat().st_ino,
             "fixed executable is not the independent immutable clone")
    for key, name in (("sourceSnapshot", "source-snapshot.json"),
                      ("nativeSummary", "native-regression-summary.json"),
                      ("inputCopy", "assembly-inputs.json"),
                      ("metadataFile", "paid-devnet-metadata.json"),
                      ("artifactCopy", "artifact-copy-receipt.json")):
        need(checked(pending[key]) == fixed / name, "fixed provenance path differs")
    need(load(pending["metadataFile"]["path"]) == pending["preflight"]["metadata"]["nodeMetadata"],
         "fixed metadata evidence file differs")
    copy_receipt = load(pending["artifactCopy"]["path"])
    need(copy_receipt == {"schema": "integrated-fixed-artifact-copy-v1",
         "method": "Pinned prior helper APFS clone; distinct inode, checked SHA256 and mode0555",
         "sourceArtifacts": spec["artifacts"], "fixedArtifacts": pending["artifacts"],
         "sourceSnapshot": spec["snapshot"], "fixedSnapshot": pending["sourceSnapshot"],
         "sourceNativeSummary": spec["regressionSummary"], "fixedNativeSummary": pending["nativeSummary"],
         "metadata": pending["metadataFile"]}, "fixed artifact copy receipt differs")
    need(Path(pending["sourceSnapshot"]["path"]).read_bytes() == checked(spec["snapshot"]).read_bytes()
         and Path(pending["nativeSummary"]["path"]).read_bytes() == checked(spec["regressionSummary"]).read_bytes(),
         "fixed provenance copy differs")
    return fixed

def validate_pending(item, input_ref, spec, current):
    path = checked(item)
    fixed = Path(spec["fixedDirectory"])
    need(path == fixed / "candidate.pending.json", "pending artifact path differs")
    pending = load(path)
    fixed_artifacts(pending, spec)
    need(pending["inputs"] == input_ref and pending["inputCopy"]["sha256"] == input_ref["sha256"]
         and load(pending["inputCopy"]["path"]) == spec
         and pending["preflight"] == current, "fixed candidate binding changed since copy")
    expected = current["metadata"]
    actual = metadata(Path(pending["artifacts"]["node"]["path"]),
                      Path(pending["artifacts"]["cli"]["path"]), spec["head"])
    # Cache and fixed paths differ; every printed metadata/version value must match.
    need({k: v for k, v in actual.items() if k != "nodeArgv"} ==
         {k: v for k, v in expected.items() if k != "nodeArgv"}, "fixed copy metadata differs")
    return pending

def validate_cli12(result_ref, pending, spec, probe):
    fixed = Path(spec["fixedDirectory"])
    result_path = checked(result_ref)
    output = fixed / "cli-owner-negative"
    need(result_path == output / "result.json", "CLI12 result belongs to another fixed artifact directory")
    plan = load(PROBE_PLAN)
    # This intentionally retains the exact old held context. If the fleet or
    # protected clock has progressed, this gate remains pending; no repinning.
    probe.verify_inputs(plan)
    result = load(result_path)
    binary = Path(pending["artifacts"]["cli"]["path"])
    need(result["status"] == "PASS" and result["checks"] == 12 and result["failure"] is None
         and result["cli"] == str(binary) and result["cliSha256"] == pending["artifacts"]["cli"]["sha256"]
         and result["expectedCommit"] == spec["head"] and result["publicStateUnchanged"] is True
         and result["secretInputsProvided"] == result["fundingInputsProvided"] == result["newSigningArtifacts"] == 0
         and result["submitFlagUsed"] is False
         and result["version"] == pending["preflight"]["metadata"]["cliVersion"],
         "CLI12 did not establish the exact new-binary negative gate")
    before, after = load(output / "before.json"), load(output / "after.json")
    need(before == after and len(before) == 4
         and sorted(row["jsonPort"] for row in before) == sorted(plan["jsonPorts"]),
         "CLI12 four-node before/after evidence differs")
    for row in before:
        need(row["sink"] == plan["hold"]["block"]
             and (int(row["header"]["blueScore"]), int(row["header"]["daaScore"])) ==
                 (plan["hold"]["blue"], plan["hold"]["daa"])
             and row["backing"]["available"] is True and row["backing"]["sink"] == row["sink"]
             and int(row["backing"]["virtualDaa"]) == int(row["virtualDaa"]),
             "CLI12 public context does not match its original held pin")
    comparable = [{key: value for key, value in row.items() if key != "jsonPort"} for row in before]
    need(all(row == comparable[0] for row in comparable), "CLI12 public peers disagree")
    receipts = [ref(checked(ref(output / name))) for name in ("before.json", "after.json")]
    expected_entries = {"before.json", "after.json", "result.json"}
    for case, kind, argv, scratch in probe.calls(plan, binary, output):
        path = output / ("panel-" + str(case["panel"]) + "-" + kind + ".json")
        row = load(checked(ref(path)))
        need(row["panel"] == case["panel"] and row["kind"] == kind and row["argv"] == argv
             and row["passed"] is True and probe.check_result(row)
             and scratch.is_dir() and not scratch.is_symlink() and list(scratch.iterdir()) == [],
             "CLI12 case missing/changed or signing artifacts appeared")
        expected_entries.update((path.name, scratch.name))
        receipts.append(ref(path))
    need({path.name for path in output.iterdir()} == expected_entries, "unexpected CLI12 output")
    return {"probe": ref(PROBE), "plan": ref(PROBE_PLAN), "result": result_ref,
            "caseAndPublicReceipts": receipts, "checks": 12,
            "scope": "Actual new CLI owner refusal at the original pinned held5565 context; no successful enrollment proof."}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("review", "assemble", "probe", "qualify"))
    parser.add_argument("--inputs", type=Path, required=True)
    parser.add_argument("--inputs-sha256", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--review", type=Path)
    parser.add_argument("--review-sha256")
    parser.add_argument("--assembly", type=Path)
    parser.add_argument("--assembly-sha256")
    parser.add_argument("--cli-result", type=Path)
    parser.add_argument("--cli-result-sha256")
    args = parser.parse_args()
    need(__debug__ and sys.version_info >= (3, 11) and sys.platform == "darwin",
         "unoptimized Python3.11+ on authorized Mac required")
    os.umask(0o077)
    input_ref = {"path": str(args.inputs), "sha256": args.inputs_sha256}
    spec = input_spec(input_ref)
    old, runner, resolver, probe = dependencies()
    fixed = Path(spec["fixedDirectory"])
    need(args.out.resolve() != fixed.resolve(), "operation output must differ from the fixed destination")
    with locked(runner):
        current = preflight(spec, runner, resolver)
        if args.mode == "review":
            need(not fixed.exists(), "new fixed destination required")
            new_directory(args.out)
            result = save(args.out / "review.json", {
                "schema": "integrated-fixed-review-v1", "helper": ref(Path(__file__).resolve()),
                "inputs": input_ref, "preflight": current, "fixedDirectory": str(fixed),
                "copyMethod": "Existing pinned helper: independent APFS clone, distinct inode, SHA256, mode0555.",
                "cli12": "NOT_EXECUTED", "runtimeActivationValidated": False,
                "sameFourAutonomousProof": "NOT_PERFORMED"})
            print(json.dumps({"review": result, "artifactCopies": 0, "cli12Executed": False}))
            return
        if args.mode == "assemble":
            need(args.review is not None and args.review_sha256 is not None, "exact review reference required")
            review_ref = {"path": str(args.review), "sha256": args.review_sha256}
            review = load(checked(review_ref))
            need(review["schema"] == "integrated-fixed-review-v1"
                 and review["helper"] == ref(Path(__file__).resolve())
                 and review["inputs"] == input_ref and review["preflight"] == current
                 and review["fixedDirectory"] == str(fixed), "candidate changed since review")
            need(not fixed.exists() and args.out != fixed, "new separate assembly output required")
            need(all(Path(value["path"]).stat().st_dev == EV.stat().st_dev
                     for value in spec["artifacts"].values()), "APFS clone must remain on same volume")
            disk_guard(500000000)
            new_directory(args.out)
            new_directory(fixed)
            try:
                save(args.out / "intent.json", {"review": review_ref, "inputs": input_ref, "preflight": current,
                                               "cli12Executed": False, "nodeSwitches": 0})
                copied = {key: old.copy_binary(value, fixed / Path(value["path"]).name)
                          for key, value in spec["artifacts"].items()}
                source_copy = old.copy_bytes(checked(spec["snapshot"]), fixed / "source-snapshot.json")
                summary_copy = old.copy_bytes(checked(spec["regressionSummary"]), fixed / "native-regression-summary.json")
                input_copy = old.copy_bytes(checked(input_ref), fixed / "assembly-inputs.json")
                fixed_metadata = metadata(Path(copied["node"]["path"]), Path(copied["cli"]["path"]), spec["head"])
                need({k: v for k, v in fixed_metadata.items() if k != "nodeArgv"} ==
                     {k: v for k, v in current["metadata"].items() if k != "nodeArgv"},
                     "fixed metadata changed during copy")
                metadata_file = save(fixed / "paid-devnet-metadata.json", fixed_metadata["nodeMetadata"])
                copy_receipt = save(fixed / "artifact-copy-receipt.json", {
                    "schema": "integrated-fixed-artifact-copy-v1",
                    "method": "Pinned prior helper APFS clone; distinct inode, checked SHA256 and mode0555",
                    "sourceArtifacts": spec["artifacts"], "fixedArtifacts": copied,
                    "sourceSnapshot": spec["snapshot"], "fixedSnapshot": source_copy,
                    "sourceNativeSummary": spec["regressionSummary"], "fixedNativeSummary": summary_copy,
                    "metadata": metadata_file})
                pending = {"schema": "integrated-fixed-copy-v1", "state": "FIXED_ARTIFACTS_COPIED_CLI12_PENDING",
                           "helper": ref(Path(__file__).resolve()), "inputs": input_ref, "review": review_ref,
                           "head": spec["head"], "fixedDirectory": str(fixed), "preflight": current,
                           "artifacts": copied, "sourceSnapshot": source_copy, "nativeSummary": summary_copy,
                           "inputCopy": input_copy, "metadataFile": metadata_file, "artifactCopy": copy_receipt,
                           "cli12": "NOT_EXECUTED", "publicReleaseQualified": False,
                           "runtimeActivationValidated": False, "sameFourAutonomousProof": "NOT_PERFORMED"}
                pending_ref = save(fixed / "candidate.pending.json", pending)
                for item in copied.values():
                    with Path(item["path"]).open("rb") as stream:
                        os.fsync(stream.fileno())
                fd = os.open(str(fixed), os.O_RDONLY)
                try:
                    os.fsync(fd)
                finally:
                    os.close(fd)
                need(preflight(spec, runner, resolver) == current, "source/evidence changed during fixed copy")
                result = save(args.out / "result.json", {"state": pending["state"], "assembly": pending_ref,
                              "cli12Executed": False, "nodeSwitches": 0, "sameFourAutonomousProof": "NOT_PERFORMED"})
                print(json.dumps(result))
                return
            except BaseException as error:
                save(args.out / "failure.json", {"state": "INCOMPLETE_FIXED_COPY", "error": repr(error),
                     "fixedDirectory": str(fixed), "automaticRetry": False, "cli12Executed": False})
                raise
        need(args.assembly is not None and args.assembly_sha256 is not None, "exact fixed-copy reference required")
        assembly_ref = {"path": str(args.assembly), "sha256": args.assembly_sha256}
        pending = validate_pending(assembly_ref, input_ref, spec, current)
        if args.mode == "probe":
            # Run only the reviewed existing script. It owns the original 12
            # cases, missing-key paths, RPC allowlist and before/after refusal.
            output = fixed / "cli-owner-negative"
            need(not output.exists(), "CLI12 output already exists; retain failed/partial evidence")
            new_directory(args.out)
            command = [sys.executable, "-B", str(PROBE), "run", "--candidate-cli", pending["artifacts"]["cli"]["path"],
                       "--expected-cli-sha256", pending["artifacts"]["cli"]["sha256"], "--expected-commit", spec["head"],
                       "--out", str(output)]
            save(args.out / "intent.json", {"assembly": assembly_ref, "probe": ref(PROBE), "argv": command,
                                           "privateKeysProvided": 0, "fundingInputsProvided": 0, "submitFlagUsed": False})
            child = None
            try:
                with (args.out / "probe.log").open("xb") as log:
                    child = subprocess.Popen(command, cwd=SOURCE, env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"),
                                             stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                                             start_new_session=True)
                    code = child.wait(timeout=660)
            finally:
                if child is not None and child.poll() is None:
                    os.killpg(child.pid, signal.SIGTERM)
                    try:
                        child.wait(timeout=30)
                    except subprocess.TimeoutExpired:
                        os.killpg(child.pid, signal.SIGKILL)
                        child.wait(timeout=30)
                save(args.out / "process.json", {"assembly": assembly_ref, "argv": command,
                     "pid": None if child is None else child.pid,
                     "returncode": None if child is None else child.returncode,
                     "log": ref(args.out / "probe.log"), "finalQualification": "NOT_PERFORMED"})
            need(code == 0, "CLI12 failed or original held context is stale; fixed copy remains pending")
            result_ref = ref(output / "result.json")
            verdict = validate_cli12(result_ref, pending, spec, probe)
            need(preflight(spec, runner, resolver) == current, "candidate changed during CLI12")
            print(json.dumps({"cli12": verdict, "finalQualification": "NOT_PERFORMED"}))
            return
        need(args.cli_result is not None and args.cli_result_sha256 is not None, "actual CLI12 receipt required")
        cli_ref = {"path": str(args.cli_result), "sha256": args.cli_result_sha256}
        cli = validate_cli12(cli_ref, pending, spec, probe)
        need(not (fixed / "candidate.json").exists(), "final candidate already exists")
        new_directory(args.out)
        candidate = {"schema": "integrated-private-fixed-candidate-v1",
                     "state": "FIXED_PRIVATE_CANDIDATE_OWNER_GATES_VERIFIED",
                     "helper": ref(Path(__file__).resolve()), "inputs": input_ref,
                     "head": spec["head"], "sourceDigest": current["sourceDigest"],
                     "assembly": assembly_ref, "artifacts": pending["artifacts"],
                     "snapshot": pending["sourceSnapshot"], "manifest": current["manifest"],
                     "cargoGates": current["cargoGates"], "nativeRegression": current["regression"],
                     "metadata": current["metadata"], "metadataFile": pending["metadataFile"],
                     "artifactCopy": pending["artifactCopy"], "cli12": cli,
                     "allSelectedNativeTestsPassed": current["regression"]["allSelectedNativeTestsPassed"],
                     "actualFailedTests": current["regression"]["actualFailedTests"],
                     "publicReleaseQualified": False, "runtimeActivationValidated": False,
                     "sameFourAutonomousProof": "NOT_PERFORMED",
                     "qualificationScope": "Fixed private artifacts, exact legacy P2 compatibility and actual owner gates only."}
        need(preflight(spec, runner, resolver) == current, "candidate changed before final receipt")
        final_ref = save(fixed / "candidate.json", candidate)
        result = save(args.out / "result.json", {"candidate": final_ref,
             "state": candidate["state"], "allSelectedNativeTestsPassed": candidate["allSelectedNativeTestsPassed"],
             "actualFailedTests": candidate["actualFailedTests"], "publicReleaseQualified": False,
             "runtimeActivationValidated": False, "sameFourAutonomousProof": "NOT_PERFORMED",
             "nodeSwitches": 0, "signatures": 0, "transactionSubmissions": 0, "clockWrites": 0})
        print(json.dumps(result))

if __name__ == "__main__":
    main()
