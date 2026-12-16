"""Check the complete partition of the 106253615 isolated Mac node tests.

A case from a different executable, a partial run or an unexpected ignore
cannot contribute to the complete result. The catalog comes from libtest.
"""
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import subprocess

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
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def listing(executable, options, expected=None):
    data = subprocess.check_output([executable, "--list", *options], stdin=subprocess.DEVNULL, timeout=30)
    if expected:
        need(hashlib.sha256(data).hexdigest() == expected, "catalog changed")
    names = re.findall(r"^([A-Za-z0-9_:]+): test$", data.decode(), re.M)
    need(len(names) == len(set(names)) and data.decode().strip().endswith(f"\n{len(names)} tests, 0 benchmarks"),
         "unexpected libtest catalog")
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


def audit(build, root, evidence):
    exe, options, names, ignored, retries, recovered, remainder = plan(build, root, evidence)
    batches = {"holder": receipt(evidence / "holder-recovery-01", recovered, len(names))}
    for i, case in enumerate(retries):
        base = root / ("private-inherited02" if i == 1 else f"private-split03-{i:02}")
        batches[base.name] = receipt(base, [case], len(names))
    rest = root / "private-remainder01"
    batches[rest.name] = receipt(rest, remainder, len(names), ignored,
                                 command=[str(exe), *options, "--test-threads=1"])
    need(digest(exe) == SHA, "remainder executable changed")
    return dict(source=PIN, tree=TREE, exeSha256=SHA, listSha256=CATALOG, ignored=ignored,
                priorFailures=retries, required=sorted(REQUIRED), batches=batches,
                passed=sum(row["passed"] for row in batches.values()), scope="ISOLATED_ONLY")
