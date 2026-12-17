"""Validate a reviewed T12 DNS release before binding. --check never starts the server."""
import argparse
import hashlib
import ipaddress
import json
import os
import re
from pathlib import Path
import subprocess
import sys


def require(condition, message):
    if not condition:
        raise ValueError(message)


def pinned(config, name):
    path = Path(config[name])
    require(path.is_absolute() and path.is_file(), f"invalid {name} path")
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1048576), b""):
            digest.update(chunk)
    require(digest.hexdigest() == config[name + "Sha256"], f"{name} SHA-256 mismatch")
    return str(path)


def command(config):
    binary = pinned(config, "binary")
    profile = pinned(config, "profile")
    revision = config["sourceCommit"]
    require(isinstance(revision, str) and re.fullmatch("[0-9a-f]{40}", revision) and int(revision, 16),
            "invalid source commit")
    version = subprocess.check_output([binary, "--version"], text=True, timeout=15).split()
    require(len(version) == 3 and version[0] == "misaka-dnsseeder" and version[-1] == revision,
            "embedded seeder commit mismatch")
    args = [binary, "--network-id", "testnet-12", "--override-params-file", profile]
    identity = json.loads(subprocess.check_output(args + ["--check-profile"], timeout=15))
    require(identity == config["identity"], "T12 profile identity mismatch")
    require(identity["network"] == "testnet-12" and identity["p2pPort"] == 26311, "unexpected network or default port")
    for key, size in (("genesis", 64), ("params", 32), ("identity", 32), ("schedule", 32)):
        require(len(bytes.fromhex(identity[key])) == size, f"missing or invalid {key}")
    require(isinstance(config["listenIPv4"], str), "expected dotted IPv4 listener")
    listen = ipaddress.IPv4Address(config["listenIPv4"])
    require(not listen.is_unspecified and not listen.is_multicast, "bind one local IPv4 address")
    port = config["localBorshPort"]
    require(type(port) is int and 0 < port <= 65535, "invalid local Borsh port")
    entries = config["anchors"]
    require(isinstance(entries, list) and entries, "empty anchors")
    anchors = []
    for entry in entries:
        require(isinstance(entry["ipv4"], str) and type(entry["port"]) is int, "invalid anchor endpoint")
        ip = ipaddress.IPv4Address(entry["ipv4"])
        require(ip.is_global and not ip.is_multicast and ip != listen, "expected a different public IPv4 anchor")
        require(entry["port"] == identity["p2pPort"], "DNS A records require the default P2P port")
        require(str(ip) not in anchors, "duplicate anchor")
        anchors.append(str(ip))
    return args + ["--listen", f"{listen}:53", "--node-wrpc-borsh", f"127.0.0.1:{port}",
                   "--anchors-only", "--anchors", ",".join(anchors)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    try:
        cmd = command(json.loads(args.manifest.read_text(encoding="utf-8")))
        if args.check:
            print(json.dumps(cmd))
            return 0
        os.execv(cmd[0], cmd)
    except (KeyError, TypeError, ValueError, OSError, subprocess.SubprocessError) as error:
        print(f"refusing T12 DNS startup ({error})", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
