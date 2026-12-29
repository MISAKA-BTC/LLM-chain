"""Run under the release supervisor. Build kaspad + misaka once per source, never for a calendar."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import subprocess
import sys

from testnet12_build_timings import EXPECTED, NODE_MODE, run
from t13_recovery_argv import audit, example

MODE = "MISAKA_T13_RELEASE_PAIR"
BINS = {"kaspad", "misaka"}
COMMAND = ["cargo", "build", "--message-format=json-render-diagnostics", "--offline", "--locked",
           "--release", "--timings", "-p", "kaspad", "--bin", "kaspad", "-p", "misaka-cli",
           "--bin", "misaka", "--features", "kaspad/evm"]


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def output(*cmd):
    return subprocess.check_output(cmd, text=True).strip()


def verify(report, target, commit):
    bins = [r for r in report["artifacts"] if "bin" in r["kind"]]
    if (report["exit_code"] or report["invalid_lines"] or report["cargo_success"] is not True
            or len(bins) != 2 or {r["name"] for r in bins} != BINS):
        raise ValueError("incomplete release pair")
    verified = {}
    for row in bins:
        name = row["name"]
        path = target / "release" / name
        if path.is_symlink() or Path(row["executable"]).resolve(strict=True) != path:
            raise ValueError("noncanonical executable")
        version = subprocess.check_output([path, "--version"], timeout=30, text=True).strip()
        if not version.startswith(name + " ") or version.split()[-1] != commit:
            raise ValueError("wrong embedded revision")
        verified[name] = dict(version=version, sha256=sha(path))
    # Actual executable and complete typed extraction. Never dispatch a signing command.
    smoke = audit(target / "release" / "misaka", verified["misaka"]["sha256"], commit, example()[0])
    verified["misaka"]["syntheticArgv"] = smoke
    return verified


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--probe", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--case", choices=("baseline", "unchanged", "revision", "rules"), required=True)
    parser.add_argument("--baseline", type=Path)
    args = parser.parse_args()
    root = Path.cwd().resolve()
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve(strict=True)
    if (args.output.resolve().is_relative_to(root) or target.is_relative_to(root)
            or any(k in os.environ for k in (MODE, NODE_MODE, "RUSTY_KASPA_NO_COMMIT_HASH"))
            or os.environ.get(EXPECTED, args.commit) != args.commit or shutil.disk_usage(target).free <= 12 << 30):
        raise ValueError("require external output, release cache, free space and clean mode")
    probe = [sys.executable, "-B", "utils/tests/build_commit.py", "--source", str(root),
             "--expected-commit", args.commit, "--build-script", str(args.probe.resolve(strict=True))]
    def pin():
        if output("git", "rev-parse", "HEAD") != args.commit or output("git", "status", "--porcelain"):
            raise ValueError("checkout moved or dirty")
        subprocess.run(probe, check=True)
    pin()
    context = dict(tree=output("git", "rev-parse", "HEAD^{tree}"), lock=sha(Path("Cargo.lock")),
                   target=str(target), source=str(root), rustc=output("rustc", "-Vv"), cargo=output("cargo", "-V"),
                   host=hashlib.sha256(platform.node().encode()).hexdigest(),
                   flags=hashlib.sha256(json.dumps({k:v for k,v in os.environ.items()
                        if k.startswith(("RUST", "CARGO_", "CC", "CXX")) and k != EXPECTED}, sort_keys=True).encode()).hexdigest())
    if args.case in ("revision", "unchanged"):
        if not args.baseline:
            raise ValueError("baseline required")
        base = json.loads(args.baseline.read_bytes())
        if (not base.get("verified") or context != base["context"] or base["command"] != COMMAND
                or (base["commit"] == args.commit) != (args.case == "unchanged")):
            raise ValueError("incomparable build conditions")
    with args.output.open("x") as log:
        report = run(COMMAND, env={**os.environ, EXPECTED: args.commit, MODE: "1"})
        report.update(commit=args.commit, context=context, case=args.case,
                      max_child_rss=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss, os=platform.system())
        try:
            pin()
            artifacts = verify(report, target, args.commit)
            if args.case in ("revision", "unchanged") and any(
                r["name"] in {"kaspa_consensus_core", "kaspa_consensus", "kaspa_utils"} and not r["fresh"]
                for r in report["artifacts"]):
                raise ValueError("shared library unexpectedly rebuilt")
            report["verified"] = artifacts
        finally:
            json.dump(report, log, indent=2)
            log.write("\n")


if __name__ == "__main__":
    main()
