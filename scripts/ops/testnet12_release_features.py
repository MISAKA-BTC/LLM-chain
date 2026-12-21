"""Reject test-only features in the ordinary Linux Testnet12 release graph."""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
REQUIRED = {"kaspad", "misaka-cli", "misaka-dnsseeder", "kaspa-consensus-core",
            "kaspa-consensus", "misaka-palw-remote"}
FORBIDDEN = {"private-integration-config", "private-integration-clock", "private-tb1-tir",
             "private-tb1-generation", "rfc12-import-failpoints", "devnet-prealloc",
             "test-clock", "test-lattice-windows", "paid-devnet", "private-paid-fixture"}


# Restrict crate-specific test switches without blocking namesakes in dependencies.
PACKAGE_FORBIDDEN = {
    "kaspa-wallet-keys": {"test-utils"},
    "kaspa-testing-integration": {"private-probe"},
    "kaspa-consensus": {"g14-t-campaign-merged", "g14-t-campaign-intended-api"},
}


def verify(graph):
    seen = set()
    for line in graph.splitlines():
        if not line.strip():
            continue
        package, sep, flags = line.removesuffix(" (*)").rpartition("|")
        if not sep or not package.strip():
            raise ValueError(f"invalid Cargo feature record {line!r}")
        name = package.split()[0]
        seen.add(name)
        unexpected = (FORBIDDEN | PACKAGE_FORBIDDEN.get(name, set())).intersection(flags.split(","))
        if unexpected:
            raise ValueError(f"{name} enables {sorted(unexpected)}")
    if REQUIRED - seen:
        raise ValueError(f"incomplete release graph {sorted(REQUIRED - seen)}")


def graph(features):
    return subprocess.check_output([
        "cargo", "tree", "--locked", "--target", "x86_64-unknown-linux-gnu",
        "-e", "normal,build", "-p", "kaspad", "-p", "misaka-cli", "-p", "misaka-dnsseeder",
        "--features", features, "--prefix", "none", "--format", "{p}|{f}",
    ], cwd=ROOT, text=True)


if __name__ == "__main__":
    try:
        verify(graph("kaspad/evm"))
    except ValueError as exc:
        sys.exit(str(exc))
    print("Testnet12 Linux release graph excludes private fixture features")
