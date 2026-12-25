#!/usr/bin/env python3
"""Check public NIST ACVP test inputs, optionally against an ACVP-Server checkout.

Use the gen-val/json-files directory from https://github.com/usnistgov/ACVP-Server.
The manifest pins the Git blob ID of each internalProjection.json. Only fields
listed in the manifest are concatenated, in order, without any length framing.
No downloads, generation of new keys, or writes to either source tree.
"""
import argparse
import hashlib
import json
from pathlib import Path


def extract(directory, spec):
    path = directory / spec["name"] / "internalProjection.json"
    raw = path.read_bytes()
    header = f"blob {len(raw)}\0".encode()
    if hashlib.sha1(header + raw, usedforsecurity=False).hexdigest() != spec["git_blob"]:
        raise ValueError(f"unmatched ACVP source revision at {path}")
    group, = (g for g in json.loads(raw)["testGroups"] if g["tgId"] == spec["group"])
    case, = (t for t in group["tests"] if t["tcId"] == spec["tc"])
    if group["parameterSet"] != spec["suite"] or case["deferred"]:
        raise ValueError(f"wrong suite or deferred vector at {path}")
    if "signature" in spec["fields"]:
        if group["signatureInterface"] != "external" or group["preHash"] != "pure" or not case["testPassed"]:
            raise ValueError(f"wrong verification interface or result at {path}")
    values = [bytes.fromhex(case[k]) for k in spec["fields"]]
    if list(map(len, values)) != spec["lengths"]:
        raise ValueError(f"field lengths differ at {path}")
    return b"".join(values)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json-files", type=Path)
    args = parser.parse_args()
    manifest = Path(__file__).resolve().with_suffix(".json")
    for name, spec in json.loads(manifest.read_text()).items():
        fixture = (manifest.parents[2] / name).read_bytes()
        if len(fixture) != sum(spec["lengths"]) or hashlib.sha256(fixture).hexdigest() != spec["sha256"]:
            raise ValueError(f"unexpected fixture bytes in {name}")
        if args.json_files and extract(args.json_files, spec) != fixture:
            raise ValueError(f"source mismatch in {name}")
        print(spec["name"], spec["suite"], spec["tc"], "source match" if args.json_files else "digest match")


if __name__ == "__main__":
    main()
