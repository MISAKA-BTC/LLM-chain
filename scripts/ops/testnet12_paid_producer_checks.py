"""Reproduce a pinned 135M capture, including negative cases against the real inventory."""
from copy import deepcopy
from hashlib import sha256
import gzip
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from testnet12_paid_producer import summarize, digest, require, unique_object


def modify(row, path, new):
    keys = path.split(".")
    for key in keys[:-1]:
        row = row[int(key) if key.isdecimal() else key]
    row[keys[-1]] = new


def verify(binary, profile, capture, folder):
    with gzip.open(capture, "rt") as f:
        rows = json.load(f, object_pairs_hook=unique_object)
    obs = summarize(rows)
    native = folder / "native.json"
    data = json.loads(native.read_bytes(), object_pairs_hook=unique_object)
    require(digest(data["sample"]) == digest(rows[0]["data"]), "different sample in native inputs")
    files = data["files"]
    require(len(set(files)) == len(files) == len(rows) and all(re.fullmatch(r"car[0-3]-[0-9]+\.bin", n) for n in files)
            and len({n[3] for n in files}) == len(rows), "unexpected carriage inputs")
    cmd = [binary, profile, native, *(folder / f for f in files)]
    active = json.loads(subprocess.check_output(cmd, timeout=90), object_pairs_hook=unique_object)
    require(active["copies"] == len(rows) and active["parent"] == obs["point"]["block"]
            and active["verifiedBonds"] == obs["unspentCoveringCollateral"]
            and active["operatingConditions"]["nonCommitteeChecked"] == obs["otherBonds"]
            and active["poolsOnObservedCoins"] == [dict(exposureSompi=n, matches=obs["commonCandidatesAtExposure"])
                                                   for n in (1, obs["directAttemptExposureSompi"])],
            "inconsistent native and RPC comparison")
    failed = []
    for path, value in [
        ("who.peer", rows[1]["who"]["peer"]), ("who.params", "00"*32), ("end", 0),
        ("data.coins.sink", "00"*64), ("data.coins.virtualDaa", 0), ("data.coins.outpoints.0.present", False),
        ("data.coins.outpoints.1.amount", 0), ("data.probes.0.exposureSompi", 0), ("data.pool.seats.0.operator", "00"*64),
        ("data.facts.0.capital.assigned", True), ("data.facts.1.capital.pending", []),
        ("data.facts.2.capital.sequence", 0), ("data.facts.0.notReadyReason", ""),
        ("data.facts.1.locked", False), ("data.facts.0.bondClaimExposure", "01"),
        ("data.admission.model.miningAuthorized", True), ("data.admission.authorityEnrolled", True),
        ("data.allocation.truncated", True), ("data.allocation.epoch.sumA", "1"),
    ]:
        changed = deepcopy(rows)
        # Mutate the same field across observers to check invariants beyond peer agreement.
        for row in changed:
            modify(row, path, value)
        try:
            summarize(changed)
        except ValueError:
            failed.append(path)
        else:
            raise ValueError(f"accepted tamper {path}")
    native_failed = []
    with tempfile.TemporaryDirectory() as tmp:
        alt = Path(tmp) / "changed.json"
        for path, value in [
            ("header.blueScore", 0), ("child.daaScore", 0), ("carriage.root", "00"*64),
            ("sample.facts.0.keyDigest", "00"*32), ("sample.facts.0.bondCollateral", 1),
            ("sample.facts.1.bondOperatorId", "00"*64), ("sample.facts.1.capital.pending", []),
            ("sample.coins.outpoints.0.amount", 0), ("sample.allocation.nextAllocationEpochDaa", 1),
        ]:
            changed = deepcopy(data)
            modify(changed, path, value)
            alt.write_text(json.dumps(changed))
            result = subprocess.run([binary, profile, alt, *cmd[3:]], timeout=90, capture_output=True)
            require(result.returncode == 101 and b"panicked at" in result.stderr and not result.stdout, path)
            native_failed.append(path)
    return dict(observation=obs, native=active, rejectedViews=failed, rejectedNative=native_failed,
                auditSha256=sha256(binary.read_bytes()).hexdigest(), profileSha256=sha256(profile.read_bytes()).hexdigest(),
                nativeInputSha256=sha256(native.read_bytes()).hexdigest())


if __name__ == "__main__":
    print(json.dumps(verify(*map(Path, sys.argv[1:])), indent=2, allow_nan=False))
