#!/usr/bin/env python3
"""Interrupt two real imports, then rebuild against an independently pinned PALWTIR1 digest."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def interrupt(child, candidates, deadline):
    while time.monotonic() < deadline:
        if child.poll() is not None:
            raise ValueError(f"import ended before interruption (exit {child.returncode})")
        for file in candidates():
            try:
                size = file.stat().st_size
            except FileNotFoundError:
                continue
            if size >= 1 << 20:
                child.kill()
                if child.wait(timeout=30) != -signal.SIGKILL:
                    raise ValueError("converter did not exit on SIGKILL")
                return
        time.sleep(0.025)
    raise TimeoutError("no file of at least 1 MiB reached the selected phase")


def run(args, root):
    out = root / "model.palwtir"
    store = root / "shared"
    store.mkdir()
    retained = store / "retained"
    retained.write_bytes(b"previous job")
    # Copy rather than link: a regression truncating the output must never affect the reference.
    shutil.copyfile(args.reference, out)
    if sha256(out) != args.sha256:
        raise ValueError("reference differs from the supplied SHA-256")

    command = [args.converter, args.source, "--out", out, "--chunk-store", store, "--tokenizer", args.tokenizer,
               "--calib", args.calib, "--stats-in", args.stats_in, "--max-window", str(args.max_window),
               "--block-mib", str(args.block_mib), "--defer-min-mib", str(args.defer_min_mib)]
    abandoned = set()
    interruptions = []
    for phase in ("chunks", "container", "retry"):
        def candidates():
            paths = (store.glob(".palw-chunks-*/payload/*/*") if phase == "chunks"
                     else root.glob(".palw-import-*/payload/model.palwtir"))
            return (p for p in paths if p.is_file() and abandoned.isdisjoint(p.parents))

        with subprocess.Popen(command, stdout=subprocess.DEVNULL) as child:
            try:
                if phase == "retry":
                    if child.wait(timeout=args.timeout) != 0:
                        raise ValueError("final import failed")
                else:
                    interrupt(child, candidates, time.monotonic() + args.timeout)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait()
        actual = sha256(out)
        if actual != args.sha256 or retained.read_bytes() != b"previous job":
            raise ValueError(f"{phase}: published artifact or retained file changed")
        if any(stage.exists() for stage in abandoned):
            raise ValueError(f"{phase}: previous partial stage still exists")
        abandoned = set(root.glob(".palw-import-*")) | set(store.glob(".palw-chunks-*"))
        if phase == "retry":
            if abandoned:
                raise ValueError("successful retry left temporary stages")
        else:
            if len(abandoned) != 2:
                raise ValueError(f"{phase}: expected two interrupted stages")
            size = sum(p.stat().st_size for stage in abandoned for p in stage.rglob("*") if p.is_file())
            interruptions.append({"phase": phase, "exit": child.returncode, "abandoned_file_bytes": size,
                                  "prior_artifact_preserved": True})
    return {"artifact_sha256": args.sha256, "interruptions": interruptions, "retry_sha256": actual,
            "retry_reclaimed_stages": True, "retained_file_preserved": True}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("converter", "source", "reference", "tokenizer", "calib", "stats_in"):
        parser.add_argument(name, type=Path)
    parser.add_argument("sha256")
    parser.add_argument("--max-window", type=int, required=True)
    parser.add_argument("--block-mib", type=int, default=2)
    parser.add_argument("--defer-min-mib", type=int, default=2)
    parser.add_argument("--timeout", type=float, default=600)
    args = parser.parse_args()
    if os.name != "posix":
        parser.error("SIGKILL recovery requires Unix")
    with tempfile.TemporaryDirectory(prefix="palw-import-test-") as work:
        print(json.dumps(run(args, Path(work)), indent=2))
