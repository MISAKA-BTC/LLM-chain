"""Replay pinned, serial libtest receipts for the isolated four-target Mac build."""
import json
from pathlib import Path

from testnet12_mac_node_suite import REQUIRED, IGNORED, digest, check_log, need, partition

MODEL = "paid_hex64::retained_replay_test::shortest_registered_job_retains_authenticated_tiles"
ASSET = "23ae215b3f4f8eb1d1438cc8e469493a7332750c01e8e512021e7eb71825b45f"
TARGETS = {"kaspa_rpc_service", "misaka", "misaka_cli", "kaspad_lib"}
ARGS = ["test", "--no-fail-fast", "--locked", "--offline", "-j2", "--timings", "--no-run",
        "-p", "kaspad", "--lib", "-p", "misaka-cli", "--bin", "misaka", "-p", "kaspa-rpc-service",
        "--features", "kaspad/private-integration-clock,kaspad/evm,misaka-cli/paid-devnet"]


def read(path):
    return json.loads(path.read_bytes())


def check_samples(samples, floor):
    need(samples and all(type(t) is int and type(n) is int and t > 0 and n >= floor for t, n in samples)
         and all(a[0] < b[0] for a, b in zip(samples, samples[1:])), "invalid capacity samples")


def check_batch(record, text, source, row, cases, options, total, ignored, log_hash):
    need(record["source"] == source and record["exeSha256"] == row["sha256"]
         and record["command"] == [row["path"], "--test-threads=1", *options]
         and record["cases"] == cases and record["ignored"] == ignored
         and type(record["exit"]) is int and record["exit"] == 0 and record["seconds"] > 0
         and record["logSha256"] == log_hash, "different invocation, receipt or log")
    check_log(text, cases, total, ignored)


def audit(directory, build, source, tree, floor, pin, prior, prior_digest):
    """Recheck every named case. Prior receipts supply names only, never outcomes."""
    need(digest(directory / "pins.sha256") == pin and digest(prior) == prior_digest,
         "changed runner manifest or historical name list")
    for line in (directory / "pins.sha256").read_text().splitlines():
        sha, filename = line.split("  ", 1)
        need(digest((directory / filename).resolve(strict=True)) == sha, "changed input " + filename)
    previous = read(prior)["rust"]
    old = previous["node"]["priorFailures"]
    required_cli = previous["cliAndRpc"]["checkedNames"]
    need(len(set(old)) == 13 and len(set(required_cli)) >= 7, "missing legacy coverage names")
    inputs = read(build / "inputs.json")
    cmd = inputs["tests"]
    need(inputs["pin"] == source and inputs["tree"] == tree and inputs["free"] >= floor
         and cmd[cmd.index("test"):] == ARGS and (build / "gate.exit").read_text().strip() == "0"
         and "tests 0 " + digest(build / "tests.log") in (build / "gate.log").read_text()
         and "cargo:rustc-env=RUSTY_KASPA_GIT_FULL_COMMIT_HASH=" + source in
         (build / "actual.log").read_text().splitlines(), "unverified test build")
    stats = [json.loads(line) for line in (build / "tests.ndjson").read_text().splitlines()]
    check_samples([(r["at"], r["free"]) for r in stats], floor)
    rows = read(build / "tests.json")
    need(set(rows) == TARGETS, "missing or unexpected binary")
    names, ignored, batches = {}, {}, {}
    for key, row in rows.items():
        exe = Path(row["path"])
        need(exe.name.rsplit("-", 1)[0] == key and digest(exe) == row["sha256"]
             and f"({exe})" in (build / "tests.log").read_text(), "wrong test executable")
        for target, ext, field in [(names, ".list", "catalog"), (ignored, ".ignored", "ignored")]:
            path = build / (key + ext)
            need(digest(path) == row[field], "catalog changed")
            # Catalog structure and live executable listings were checked by the pinned runner.
            target[key] = [line[:-6] for line in path.read_text().splitlines() if line.endswith(": test")]
        need(len(names[key]) == len(set(names[key])) and set(ignored[key]) <= set(names[key]), "bad list")
    node = "kaspad_lib"
    need(rows[node]["ignored"] == IGNORED and len(ignored[node]) == 3 and len(names[node]) == 1353,
         "node exclusion list or count changed")
    passed = set(names[node]) - set(ignored[node])
    need(REQUIRED | set(old) <= passed and set(required_cli) <=
         set().union(*(names[k] for k in TARGETS - {node})) and MODEL in names["misaka_cli"],
         "required or previously failing case absent")

    def batch(label, key, cases, options, omit=None):
        receipt = directory / (label + ".json")
        log = directory / (label + ".log")
        metrics = directory / (label + ".metrics")
        record = read(receipt)
        text = log.read_text(errors="replace")
        check_batch(record, text, source, rows[key], cases, options, len(names[key]),
                    omit or [], digest(log))
        check_samples([json.loads(line) for line in metrics.read_text().splitlines()], floor)
        batches[label] = {p.name: digest(p) for p in (receipt, log, metrics)}
        return text

    raw = batch("smol", "misaka_cli", [MODEL], ["--exact", MODEL, "--include-ignored", "--nocapture"])
    fixture = read(directory / "fixture.json")["fixture"]
    need("archive_bytes=343216384" in raw and fixture["modelSha256"] == ASSET
         and fixture["archiveBytes"] == 343216384 and fixture["positions"] == 98
         and all(fixture[k] == v for k, v in read(directory / "smol.json").items()), "model differs")
    for key in sorted(TARGETS - {node}):
        batch(key, key, names[key], ["--include-ignored"])
    first = sorted(REQUIRED)
    rest = [case for case in names[node] if case not in REQUIRED]
    partition(names[node], ignored[node], [first, rest])
    batch("node-award", node, first, ["--exact", *first])
    batch("node-rest", node, rest, ["--exact", *[x for case in first for x in ("--skip", case)]], ignored[node])
    counts = {key: len(cases) for key, cases in names.items()}
    counts[node] = len(passed)
    need(read(directory / "suite.json") == dict(source=source, passed=counts, ignored=ignored[node],
         assetsChecked=True, publicQualification=False) and (directory / "run.exit").read_text().strip() == "0",
         "missing successful full run")
    return dict(source=source, tree=tree, counts=counts, batches=batches, scope="ISOLATED_ONLY",
                node=dict(required=first, priorFailures=old, ignored=ignored[node], passed=len(passed)),
                cliAndRpc=dict(checkedNames=required_cli), publicQualification=False,
                namedRustTests=sorted(x.rsplit("::", 1)[-1] for x in first + required_cli),
                realModel=dict(namedTest=MODEL.rsplit("::", 1)[1], inputArtifactSha256=ASSET,
                               archiveBytes=fixture["archiveBytes"], verificationSha256=digest(directory / "fixture.json")))
