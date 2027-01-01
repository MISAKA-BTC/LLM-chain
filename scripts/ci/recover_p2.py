#!/usr/bin/env python3
"""Restore only the pinned public P2 test inputs from one or more local exports."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory

PIN = "5376134f70099439a2ac8d4d516ff8410d27c3f51f3a096cf1269b940422ca04"
NAMES = ("genesis.borsh", "economics.json", "gc2.borsh", "capture.json", "state.borsh", "selected-ancestry.json")
PROFILE = Path(__file__).resolve().parents[2] / "consensus/core/src/palw_gc2/fixtures/blue3710-isolated-p2.borsh"


def digest(path):
    with path.open("rb") as stream:
        sha = hashlib.sha256()
        for part in iter(lambda: stream.read(1 << 20), b""):
            sha.update(part)
        return sha.hexdigest()


def restore(roots, destination):
    if destination.exists() or destination.is_symlink():
        raise ValueError("choose a new destination")
    candidates = {name: [] for name in (*NAMES, "fixture-manifest.json")}
    if PROFILE.is_file():
        candidates["gc2.borsh"].append(PROFILE)
    for root in roots:
        if not root.is_dir():
            raise ValueError(f"missing export directory {root}")
        for path in root.rglob("*"):
            if path.name in candidates and not path.is_symlink() and path.is_file():
                candidates[path.name].append(path)

    def find(name, expected):
        return next((path for path in candidates[name] if digest(path) == expected), None)

    manifest = find("fixture-manifest.json", PIN)
    if manifest is None:
        raise ValueError("no original fixture-manifest.json matched SHA256 " + PIN)
    files = json.loads(manifest.read_bytes())["files"]
    selected = {name: find(name, files[name]) for name in NAMES}
    missing = [name for name, path in selected.items() if path is None]
    if missing:
        raise ValueError("missing or mismatched public inputs " + ", ".join(missing))
    selected["fixture-manifest.json"] = manifest
    with TemporaryDirectory(dir=destination.parent) as work:
        ready = Path(work) / "fixture-held5565"
        ready.mkdir()
        for name, source in selected.items():
            output = ready / name
            shutil.copyfile(source, output)
            if digest(output) != (PIN if name == "fixture-manifest.json" else files[name]):
                raise ValueError(f"input changed while copying {name}")
        ready.rename(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("exports", type=Path, nargs="+")
    args = parser.parse_args()
    try:
        restore(args.exports, args.destination)
    except (OSError, ValueError) as error:
        parser.error(str(error))
