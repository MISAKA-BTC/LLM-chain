"""Check the complete partition of the 106253615 isolated Mac node tests.

A case from a different executable, a partial run or an unexpected ignore
cannot contribute to the complete result. The catalog comes from libtest.
"""
from collections import Counter
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile

PIN = "106253615bacc8d4abfb557402ccb54e910f9b7e"
TREE = "ad85b3f117f2f23928920bb49bfc0c8a68fe5c77"
EXE = "kaspad_lib-b5337b612d9c63c2"
SHA = "ff48531034bc58ed31977bda7417f777b767a8e82dbb7acef43a24d455af0c95"
CATALOG = "38d80371c06cc78a0c62fae101034f247809e6b2b7be381b309a8010c74a4233"
IGNORED = "cf12b32216924c07c3b25423455b4a316b3b6d940236b1588b034f6f8940b283"
CASES = "e23c15e71449e31e023d5be0f761f33693be5be26ca3f93db127be9cea219838"
HOLDER = "d8257db96e7a1136829506d4e4a6e1073d112196caae1c8fd14e0f0cb726a1cd"
REQUIRED = {"palw_tb1_holder::managed_gc::tests::" + name for name in (
    "public_window_release_is_required_and_old_absolute_gc_draft_is_rejected",
    "restart_recovers_pending_claims_and_keeps_completed_slots_charged",
)}


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def digest(path):
    need(path.resolve(strict=True) == path and path.is_file(), "noncanonical test input")
    checksum = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            checksum.update(chunk)
    return checksum.hexdigest()


def listing(executable, options, expected=None):
    data = subprocess.check_output([executable, "--list", *options], stdin=subprocess.DEVNULL, timeout=30)
    if expected:
        need(hashlib.sha256(data).hexdigest() == expected, "catalog changed")
    lines = data.decode().splitlines()
    names = [line[:-6] for line in lines if re.fullmatch(r"[A-Za-z0-9_:]+: test", line)]
    summary = f"{len(names)} test" + ("" if len(names) == 1 else "s") + ", 0 benchmarks"
    expected_lines = [name + ": test" for name in names] + ([""] if names else []) + [summary]
    need(len(names) == len(set(names)) and lines == expected_lines, "unexpected libtest catalog")
    return names


def partition(all_names, ignored, groups):
    covered = [case for group in groups for case in group]
    need(len(all_names) == len(set(all_names)) and Counter(covered) == Counter(all_names),
         "missing, duplicate or unexpected cases")
    need(set(ignored) <= set(groups[-1]), "ignore outside remainder")


def plan(build, root, evidence):
    exe = build / "native-target/debug/deps" / EXE
    previous = root / "previous-failed-cases.json"
    holder = evidence / "holder-recovery-01.json"
    need(digest(exe) == SHA and digest(previous) == CASES and digest(holder) == HOLDER, "wrong input pin")
    names = listing(exe, [], CATALOG)
    ignored = listing(exe, ["--ignored"], IGNORED)
    retries = json.loads(previous.read_bytes())
    recovered = json.loads(holder.read_bytes())["cases"]
    options = ["--exact"]
    for case in sorted(retries + recovered):
        options.extend(["--skip", case])
    remainder = listing(exe, options)
    partition(names, ignored, [retries, recovered, remainder])
    need(REQUIRED <= set(recovered) and len(retries) == 13 and len(recovered) == 26, "wrong selected cases")
    return exe, options, names, ignored, retries, recovered, remainder


def check_log(text, cases, total, ignored=()):
    lines = text.strip().splitlines()
    n = len(cases)
    need(0 < n <= total and len(set(cases)) == n and set(ignored) <= set(cases), "invalid batch")
    need(lines and lines[0] == f"running {n} test" + ("s" if n != 1 else ""), "wrong test count")
    # A child fixture may write a filtered summary. Only the outer result
    # can close this batch. /usr/bin/time metrics may follow the summary.
    summaries = list(re.finditer(r"^test result: .+$", text, re.M))
    need(summaries, "missing result")
    final = summaries[-1]
    expected = (rf"test result: ok\. {n-len(ignored)} passed; 0 failed; {len(ignored)} ignored; "
                rf"0 measured; {total-n} filtered out; finished in [0-9.]+s")
    need(re.fullmatch(expected, final[0]) and not re.search(r"^(?:test |running )", text[final.end():], re.M),
         "wrong outer result")
    # isolated_chain_clock and cold reopen trials invoke this same test
    # executable recursively. A nested success never stands for its parent.
    depth = closed = 0
    outer = []
    child = (rf"test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; "
             rf"{total-1} filtered out; finished in [0-9.]+s")
    for line in lines[1:]:
        if line == "running 1 test":
            depth += 1
        elif line.startswith("test result:"):
            if depth == 0:
                need(closed == len(summaries) - 1, "multiple outer summaries")
                break
            need(re.fullmatch(child, line), "bad nested test result")
            depth -= 1
            closed += 1
        elif not depth:
            outer.append(line)
    need(not depth and line == final[0], "incomplete nested run")
    section = "\n".join(outer)
    labels = list(re.finditer(r"^test ([A-Za-z0-9_:]+) \.\.\. ", section, re.M))
    need(Counter(m[1] for m in labels) == Counter(cases), "incomplete or ambiguous test labels")
    for i, label in enumerate(labels):
        tail = section[label.end():labels[i+1].start() if i+1 < n else len(section)].strip()
        need(not re.search(r"^(?:running \d+ tests?$|test result:)", tail, re.M), "nested outcome")
        if label[1] in ignored:
            need(re.fullmatch(r"ignored(?:, [^\n]+)?", tail), "missing original ignore")
        else:
            need(tail and tail.splitlines()[-1] == "ok" and not tail.startswith(("ignored", "FAILED")),
                 "missing positive outcome: " + label[1])


def receipt(base, cases, total, ignored=(), *, command=None):
    path = base.with_suffix(".json")
    log = base.with_suffix(".log")
    need(all(f.resolve(strict=True) == f and f.is_file() for f in (path, log)), "noncanonical receipt")
    data, output = path.read_bytes(), log.read_bytes()
    meta = hashlib.sha256(data).hexdigest()
    row = json.loads(data)
    need(row["source"] == PIN and row["exeSha256"] == SHA and type(row["exit"]) is int and row["exit"] == 0
         and hashlib.sha256(output).hexdigest() == row["logSha256"], "wrong source, executable, status or log")
    if command is not None:
        need(row["command"] == command and row["ignored"] == ignored, "wrong remainder command or ignores")
    if "case" in row:
        need([row["case"]] == cases and row["passed"] is True, "wrong retry")
    elif "cases" in row:
        need(row["cases"] == cases and row["tree"] == TREE, "wrong batch")
    else:
        need(len(cases) == row["selected"] == row["passed"] == 1, "wrong individual rerun")
    check_log(output.decode(errors="replace"), cases, total, ignored)
    return dict(receiptSha256=meta, logSha256=row["logSha256"], selected=len(cases), passed=len(cases)-len(ignored))


METADATA_CARGO_SHA = "46c9483604e913070b085dc5acf972bc560395c10dfec1cdb389c4b6bf17cf67"
NOTIFY = "palw_artifact_pin::tests::the_pinners_readiness_reaches_the_notify_socket"


@contextmanager
def socket_temp(volume, parent=Path("/private/tmp")):
    """Bind at the longest PID suffix before starting the serial Mac partition."""
    with tempfile.TemporaryDirectory(prefix="m12-", dir=parent) as temp:
        path = Path(temp)
        st = path.stat()
        need(path.resolve(strict=True) == path and st.st_dev == volume.stat().st_dev
             and st.st_uid == os.getuid() and st.st_mode & 0o777 == 0o700, "wrong temp directory")
        address = path / "misaka-notify-2147483647.sock"
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as probe:
            probe.bind(os.fspath(address))
        address.unlink()
        yield temp, len(os.fsencode(address))


def check_workspace(metadata):
    members = metadata["workspace_members"]
    defaults = metadata["workspace_default_members"]
    worker = [row["id"] for row in metadata["packages"] if row["name"] == "misaka-palw-worker"]
    need(len(worker) == 1 and worker[0] in members and len(members) == len(set(members)) > 50
         and Counter(defaults + worker) == Counter(members), "unexpected Cargo default members")
    return dict(members=len(members), defaultMembers=len(defaults))


@contextmanager
def isolated_test_env(volume, workspace, cargo, *, parent=Path("/private/tmp")):
    """Check both external dependencies before starting the long Mac node partition.

    Use the installed, pinned Cargo directly for the metadata test. Its rustup
    proxy would try to find toolchains under the empty, private HOME.
    """
    need(digest(workspace / "rust-toolchain.toml") ==
         "10fe019a963ff62c5314ccd3f3eeb1f1d4711ad7683e28bfafe944b8af4761f5", "wrong toolchain pin")
    cargo_sha = digest(cargo)
    need(cargo_sha == METADATA_CARGO_SHA, "wrong metadata Cargo")
    need(digest(workspace / "Cargo.toml") ==
         "9fb3533c83ace2c95b74af65dfe300ebd7a078fe6845657caf4d3866dfbdb114", "wrong workspace manifest")
    with tempfile.TemporaryDirectory(dir=volume) as home, socket_temp(volume, parent) as (temp, size):
        flags = dict(HOME=home, TMPDIR=temp, CARGO=str(cargo), RUSTUP_AUTO_INSTALL="0")
        env = dict(flags, PATH=os.environ["PATH"])
        options = dict(cwd=workspace / "kaspad", env=env, stdin=subprocess.DEVNULL, timeout=30)
        version = subprocess.check_output([cargo, "--version"], **options).decode().strip()
        need(version.startswith("cargo 1.93.0 "), "wrong Cargo version")
        raw = subprocess.check_output([cargo, "metadata", "--no-deps", "--format-version", "1",
                                       "--manifest-path", workspace / "Cargo.toml", "--offline", "--locked"], **options)
        metadata = json.loads(raw)
        need(metadata["workspace_root"] == str(workspace), "wrong Cargo workspace")
        report = check_workspace(metadata)
        need(digest(cargo) == cargo_sha, "Cargo changed during preflight")
        yield flags, dict(report, cargoSha256=cargo_sha, version=version, socketBytes=size)
        need(digest(cargo) == cargo_sha, "Cargo changed during tests")


def failed_remainder(base, command, cases, ignored):
    """Retain the failed partition as evidence only. No partial results count."""
    meta, log = base.with_suffix(".json"), base.with_suffix(".log")
    need(all(path.resolve(strict=True) == path and path.is_file() for path in (meta, log)), "noncanonical failed receipt")
    data, output = meta.read_bytes(), log.read_bytes()
    fingerprint = hashlib.sha256(data).hexdigest()
    record = json.loads(data)
    need(record["source"] == PIN and record["tree"] == TREE and record["exeSha256"] == SHA
         and record["cases"] == cases and record["ignored"] == ignored and record["command"] == command
         and type(record["exit"]) is int and record["exit"] == 101 and hashlib.sha256(output).hexdigest() == record["logSha256"],
         "wrong failed partition")
    text = output.decode(errors="replace")
    need("test " + NOTIFY + " ... FAILED" in text and "path must be shorter than SUN_LEN" in text
         and text.strip().splitlines()[-1].startswith("test result: FAILED."), "missing socket failure")
    return dict(receiptSha256=fingerprint, logSha256=record["logSha256"], exit=record["exit"])


def audit(build, root, evidence):
    exe, options, names, ignored, retries, recovered, remainder = plan(build, root, evidence)
    batches = {"holder": receipt(evidence / "holder-recovery-01", recovered, len(names))}
    for i, case in enumerate(retries):
        base = root / ("private-inherited02" if i == 1 else f"private-split03-{i:02}")
        batches[base.name] = receipt(base, [case], len(names))
    command = [str(exe), *options, "--test-threads=1"]
    prior = failed_remainder(root / "private-remainder01", command, remainder, ignored)
    rest = root / "private-remainder02"
    batches[rest.name] = receipt(rest, remainder, len(names), ignored, command=command)
    row = json.loads(rest.with_suffix(".json").read_bytes())
    need(row["previousFailure"] == prior and row["socketBindChecked"] is True
         and type(row["socketBytes"]) is int and 0 < row["socketBytes"] < 104, "missing socket preflight")
    need(digest(exe) == SHA, "remainder executable changed")
    return dict(source=PIN, tree=TREE, exeSha256=SHA, listSha256=CATALOG, ignored=ignored,
                priorFailures=retries, failedRemainder=prior, required=sorted(REQUIRED), batches=batches,
                passed=sum(row["passed"] for row in batches.values()), scope="ISOLATED_ONLY")


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description="Check the private Mac test environment without running the suite")
    parser.add_argument("--volume", type=Path, required=True)
    parser.add_argument("--workspace", type=Path, required=True)
    parser.add_argument("--cargo", type=Path, required=True)
    args = parser.parse_args()
    with isolated_test_env(args.volume, args.workspace, args.cargo) as (_, preflight):
        print(json.dumps(preflight, sort_keys=True))
