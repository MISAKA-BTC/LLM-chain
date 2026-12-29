"""Preflight actual misaka argv vectors, never shell strings or signing data.

stdin = JSON list of argument lists (exclude executable, include global options).
The report binds the canonical argument list, exact binary and commit. A report
does not imply selected-state, funding or permission checks have passed.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def example():
    """Offline parser regression only. It cannot establish operational readiness."""
    file = Path(__file__).resolve().parents[2] / "misaka/apps/cli/src/argv_check_cases.txt"
    records = [line.split("|", 1) for line in file.read_text().splitlines()]
    return [[arg.replace("@hash", "ab" * 64) for arg in argv.split()] for _, argv in records], [k for k, _ in records]


def check(rows, paths):
    require(isinstance(rows, list) and 0 < len(rows) <= 256 and len(paths) == len(rows), "incomplete inventory")
    set_of_routes = set(example()[1])
    required = set_of_routes.copy()
    roles, files, manifests, networks, authorities, approvals, rosters = (set() for _ in range(7))
    sets = {k: set() for k in ("authorize", "prove", "bind", "prepare", "inspect", "parts")}
    packets, submissions = set(), set()
    for row, route in zip(rows, paths):
        def value(flag):
            require(row.count(flag) == 1 and row[-1] != flag, "missing or duplicate option " + flag)
            return row[row.index(flag) + 1]
        require(route in set_of_routes, "unexpected route")
        networks.add(value("--network"))
        required.discard(route)
        action = route.split()[-1]
        if action == "prepare-tb1-keys":
            require("--existing-only" in row, "custody creation not supported")
        if action in ("review-tb1-enrollment", "approve-tb1-enrollment"):
            manifests.add((value("--mandate"), value("--duty-policy")))
        if action == "approve-tb1-enrollment":
            roles.add(value("--role"))
            files.add(value("--approval-out"))
            approvals.add(value("--approved"))
        if action in ("prepare-tb1-recovery", "authorize-tb1-recovery"):
            rosters.add(value("--readiness"))
        if action in ("authorize-tb1-recovery", "fund-tb1-recovery", "review-tb1-recovery"):
            authorities.add(value("--approved-assignment"))
        if action in ("authorize-tb1-recovery", "prove-tb1-keys", "bind-tb1-keys"):
            group = sets[action.split("-")[0]]
            seat = value("--seat")
            require(seat not in group, "repeated seat")
            group.add(seat)
        if action in ("fund-tb1-recovery", "bind-tb1-keys"):
            packets.add(value("--output-packet"))
        if action == "submit-paid-hex64":
            packet = value("--packet")
            require(packet not in submissions, "duplicate submission")
            submissions.add(packet)
        if route.startswith("palw resident-authority "):
            if action in ("prepare", "inspect"):
                sets[action].add(value("--kind"))
            elif action == "sign-duty-part":
                sets["parts"].add(value("--role"))
    require(len(networks) == 1 and networks <= {"mainnet", "testnet-13", "devnet", "devnet-1"}, "wrong or mixed network")
    require(not required and len(manifests) == len(rosters) == len(authorities) == len(approvals) == 1,
            "missing route or mixed enrollment, readiness or assignment")
    require(roles == {"owner", "operator", "worker", "payer"} and len(files) == 4, "incomplete enrollment")
    require(len(sets["authorize"]) >= 3 and sets["authorize"] <= set("0123")
            and sets["prove"] == sets["bind"] == set("0123"), "incomplete seat coverage")
    require(packets == submissions and len(packets) == 5, "missing or reused funding packet")
    require(sets["prepare"] == sets["inspect"] == {"duty-keys", "operation-policy", "common-fees", "managed-archives"}
            and sets["parts"] == {"owner", "worker"}, "incomplete duty coverage")


def digest(path):
    with path.open("rb") as f:
        h = hashlib.sha256()
        for block in iter(lambda: f.read(1024 * 1024), b""):
            h.update(block)
        return h.hexdigest()


def audit(binary, sha256, commit, rows, *, launch=False):
    if launch:
        from t13_recovery_launch import check_launch, rows_for_launch
        plan = rows
        rows = rows_for_launch(plan)
    binary = binary.resolve(strict=True)
    require(len(commit) == 40 and all(c in "0123456789abcdef" for c in commit), "full commit required")
    require(digest(binary) == sha256, "wrong binary")
    data = json.dumps(rows, separators=(",", ":"), ensure_ascii=False).encode()
    require(len(data) <= 1048576, "oversized inventory")
    with tempfile.TemporaryDirectory() as empty:
        proc = subprocess.run([str(binary), "--check-argv"], input=data, capture_output=True,
                              timeout=60, env={"HOME": empty, "LC_ALL": "C"}, cwd=empty)
    require(proc.returncode == 0 and not proc.stderr and digest(binary) == sha256, "parser failed or binary changed")
    report = json.loads(proc.stdout)
    require(report["mode"] == "parse-only-v1" and report["commit"] == commit, "wrong mode or commit")
    coverage = None
    if launch:
        coverage = check_launch(plan, report["paths"])
        coverage["planSha256"] = hashlib.sha256(json.dumps(plan, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    else:
        check(rows, report["paths"])
    return dict(mode=report["mode"], commit=commit, binarySha256=sha256,
                coverage=coverage, argvSha256=hashlib.sha256(data).hexdigest(), checked=len(rows))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("sha256")
    parser.add_argument("commit")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--fixture", action="store_true", help="synthetic parser inventory only")
    mode.add_argument("--launch", action="store_true", help="require grouped operator command plan for every seat")
    args = parser.parse_args()
    try:
        rows = example()[0] if args.fixture else json.loads(sys.stdin.buffer.read(1048577))
        report = audit(args.binary, args.sha256, args.commit, rows, launch=args.launch)
        print(json.dumps(dict(report, synthetic=args.fixture)))
    except (OSError, KeyError, IndexError, ValueError, TypeError, subprocess.SubprocessError):
        sys.exit("recovery argv verification failed")
