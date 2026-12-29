"""Offline checks for an externally pinned ordinary kaspad. No D11 pass or activation."""
import argparse
import hashlib
import json
import platform
from pathlib import Path
import subprocess
import sys
import tempfile

from devnet_network_parity import digest
from devnet_verification import require, unique

# Explicit historical control, never the next release.
CONTROLS = {"devnet": ["--devnet"], "testnet-10": ["--testnet", "--netsuffix=10"], "mainnet": []}
FEATURES = {"ordinary": (False, False), "core-clock": (True, False), "private-clock": (True, True)}


def verify(doc, code, network, commit, build, paid):
    clock, private = FEATURES[build]
    ordinary = build == "ordinary"
    expected = ordinary and not paid
    require(doc["kind"] == "offlineReleaseV1" and doc["network"] == network, "wrong release")
    require(doc["commit"] == commit and digest(commit, 40), "wrong revision")
    arch = {"arm64": "aarch64", "amd64": "x86_64"}.get(platform.machine().lower(), platform.machine().lower())
    os_name = {"darwin": "macos", "linux": "linux"}[sys.platform]
    require((doc["arch"], doc["os"]) == (arch, os_name), "different host target")
    for key, value in {
        "commitPresent": True, "testClockCompiled": clock, "privateConfigCompiled": private,
        "evm": True, "preallocationCompiled": False, "isolated": False, "ordinary": ordinary,
        "paidRequested": paid, "requestedContractsSatisfied": not paid,
        "selectionChecked": False, "bootstrapAudited": False, "signingAuthorized": False,
        "staticChecksPassed": expected,
    }.items():
        require(doc[key] is value, "unexpected " + key)
    require(code == (0 if expected else 1), "wrong process exit")
    rows = doc["checks"]
    require({row["stage"] for row in rows} >= {"Release", "Genesis", "Duties", "Exec", "Market", "NonRewardQf1"},
            "incomplete contract checks")
    require(any(row["stage"] == "NonRewardQf1" and row["reason"] == "REVIEW_HOLD" for row in rows), "missing hold")
    failures = [r for r in rows if r["required"] is True and r["status"] in ("Missing", "Invalid")]
    require(bool(failures) == paid, "wrong prerequisite status")
    if paid:
        require(any(r["contract"] == "producer identity" for r in failures), "missing producer key undetected")
    identity = tuple(doc[k] for k in ("genesis", "params", "schedule"))
    require(all(digest(x, n) for x, n in zip(identity, (128, 64, 64))), "missing contract identity")
    return identity


def sha(path):
    with path.open("rb") as f:
        h = hashlib.sha256()
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
        return h.hexdigest()


def run(binary, commit, checksum, build):
    require(digest(commit, 40) and digest(checksum) and sha(binary) == checksum, "unpinned binary")
    # Do not rely on --check-release alone to keep a regression offline.
    if sys.platform == "darwin":
        guard = ["/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)(deny network*)(deny file-write*)"]
    elif sys.platform == "linux":
        guard = ["unshare", "--user", "--map-root-user", "--net", "--"]
    else:
        raise ValueError("no isolated process wrapper for this host")
    with tempfile.TemporaryDirectory() as home:
        root = Path(home)
        config = root / "local.toml"
        config.write_text("testnet = true\nnetsuffix = 10\n")
        initial = config.read_bytes()

        def probe(*args):
            result = subprocess.run([*guard, str(binary), "--check-release", "--appdir", str(root / "unused"), *args],
                                    capture_output=True, timeout=60, cwd=home, stdin=subprocess.DEVNULL,
                                    env={"HOME": home, "TMPDIR": home, "PATH": "/usr/bin:/bin"})
            require(list(root.iterdir()) == [config] and config.read_bytes() == initial, "unexpected file changes")
            return result

        records = {}
        origins = set()
        for network, args in CONTROLS.items():
            rows = []
            for paid in (False, True):
                p = probe(*args, *(["--palw-produce"] if paid else []))
                require(p.stdout, f"{network} produced no report, exit {p.returncode}: {p.stderr[:256]!r}")
                doc = json.loads(p.stdout, object_pairs_hook=unique)
                identity = verify(doc, p.returncode, network, commit, build, paid)
                if not paid:
                    require(identity[0] not in origins, "reused genesis")
                    origins.add(identity[0])
                    baseline = identity
                require(identity == baseline, "a duty changed the release")
                rows.append(doc)
            records[network] = rows
        p = probe("--configfile", str(config))
        require(json.loads(p.stdout, object_pairs_hook=unique) == records["testnet-10"][0]
                and p.returncode == (0 if build == "ordinary" else 1), "TOML and CLI differ")
        for args, status, message in [
            (["--netsuffix=13"], 2, b"--netsuffix requires --testnet"),
            (["--testnet", "--devnet"], 1, b"select only one network"),
            (["--testnet", "--netsuffix=13"], 1, b"approved independent Genesis"),
        ]:
            p = probe(*args)
            require(p.returncode == status and not p.stdout and message in p.stderr, "wrong refusal for " + str(args))
        require(sha(binary) == checksum, "changed executable")
        return {"kind": "offlineReleaseChecksV1", "binarySha256": checksum, "commit": commit, "build": build,
                "controls": records, "t13": "pending-independent-genesis", "d11Verified": False}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--build", choices=FEATURES, required=True)
    options = parser.parse_args()
    print(json.dumps(run(options.binary.resolve(strict=True), options.commit, options.sha256, options.build)))
