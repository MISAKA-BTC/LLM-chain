"""Merge isolated Mac Rust receipts only after proving complete target coverage."""
import json
import re
import hashlib
from pathlib import Path

import testnet12_mac_suites as cli
import testnet12_mac_node_suite as node
from testnet12_mac_node_suite import PIN, TREE, digest, need

PQ_NAMES = {
    "config::params::pq_fence::tests::" + name for name in (
        "normal_t12_config_refuses_unpinned_pq_even_with_matching_params",
        "pq_fence_checks_the_restored_parent_and_never_relabels_unpaid_assets",
        "pq_fence_rejects_rosters_that_cannot_carry_one_block_of_v1_recovery_signatures",
    )
}
PQ_ARGS = ["test", "--no-fail-fast", "--locked", "--offline", "-j2", "-p", "kaspa-consensus-core",
           "--lib", "--features", "evm,private-integration-config", "--", "config::params::pq_fence::",
           "--test-threads=1"]
RUNNERS = {
    "pq-queued01": "aff44d1f2a30cdee456d4756cfc302e0f50cf241db31fd9998a4f81d2e7440de",
    "private-split03": "02b97384c67fd253d915e8402bc006980c93dc944c8d5d7185d1d8083c9191ee",
    "remaining02b": "12431c0bb157b4d3dcf71c442547a23b71b2c8d544c2d4615516d6963344f5d5",
}


def pq_result(text):
    need(len(re.findall(r"^test result:", text, re.M)) == 1, "ambiguous PQ summary")
    summary = re.search(r"^test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; \d+ filtered out;"
                        r" finished in [0-9.]+s\s*\Z", text, re.M)
    passed = re.findall(r"^test (config::params::pq_fence::[\w:]+) \.\.\. ok$", text, re.M)
    need(summary and int(summary[1]) == len(set(passed)) == len(passed) and PQ_NAMES <= set(passed),
         "incomplete PQ fence coverage")
    return passed


def pq_audit(build, evidence):
    receipt = evidence / "pq-queued01.json"
    row = json.loads(receipt.read_bytes())
    name = re.fullmatch(r"(106253615-pqcheck-[0-9]+)-pq-core\.log", row["log"])
    need(name and type(row["exit"]) is int and row["exit"] == 0
         and row["source"] == PIN and row["tree"] == TREE, "wrong PQ source or unsuccessful run")
    path = build / row["log"]
    recipe, raw = path.with_suffix(".json").read_bytes(), path.read_bytes()
    need(hashlib.sha256(recipe).hexdigest() == row["recipeSha256"] and
         hashlib.sha256(raw).hexdigest() == row["logSha256"], "PQ log or recipe changed")
    cmd = json.loads(recipe)
    argv, flags = cmd["cmd"], cmd["flags"]
    need(cmd["pin"] == PIN and cmd["tree"] == TREE and flags["RUSTY_KASPA_EXPECTED_COMMIT"] == PIN
         and Path(flags["CARGO_TARGET_DIR"]) == build / "native-target"
         and flags["CARGO_INCREMENTAL"] == flags["CARGO_PROFILE_DEV_DEBUG"] == flags["CARGO_PROFILE_TEST_DEBUG"] == "0"
         and argv.count("test") == 1 and argv[argv.index("test"):] == PQ_ARGS, "wrong PQ profile")
    probe = build / (name[1] + "-probe.log")
    need("cargo:rustc-env=RUSTY_KASPA_GIT_FULL_COMMIT_HASH=" + PIN in probe.read_text().splitlines(),
         "wrong PQ build probe")
    stats = build / (name[1] + "-stats.jsonl")
    samples = [json.loads(line) for line in stats.read_text().splitlines()]
    need(samples and min([cmd["free"], *(free for _, free in samples)]) > 32_177_635_910 and
         all(a[0] < b[0] for a, b in zip(samples, samples[1:])), "missing PQ resource evidence")
    return dict(row, namedTests=pq_result(raw.decode()), statsSha256=digest(stats), probeSha256=digest(probe))


def audit(build, root, evidence, receipt):
    for runner, pin in RUNNERS.items():
        need(digest(evidence / (runner+".py")) == pin and
             (evidence / (runner+".exit")).read_text().strip() == "0", "runner incomplete or changed: " + runner)
    native = node.audit(build, root, evidence)
    need(native == json.loads((evidence / "node-suite02.json").read_bytes()), "node replay differs")
    other = cli.audit(build, evidence, receipt)
    pq = pq_audit(build, evidence)
    counts = dict(other["checkedSuites"], kaspad_lib=native["passed"])
    need(native["source"] == other["source"] == pq["source"] == PIN and native["passed"] == 1350
         and len(native["ignored"]) == 3, "different source or incomplete coverage")
    names = sorted(name.rsplit("::", 1)[1] for name in native["required"] + other["checkedNames"])
    return dict(source=PIN, node=native, cliAndRpc=other, pqCore=pq, counts=counts, namedRustTests=names,
                realModel=dict(namedTest="shortest_registered_job_retains_authenticated_tiles",
                               archiveBytes=other["archiveBytes"], inputArtifactSha256=cli.MODEL,
                               verificationSha256=other["evidenceSha256"]))
