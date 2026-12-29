"""Offline prerequisites for reviewing a first TB1 recovery on a stopped short-Court drill.

Exit 2 for unmet local conditions. Exit 0 permits proceeding to live checks only.
No custody file is opened. No live eligibility, approval or journal is inferred.
"""
import argparse
import hashlib
import json
from pathlib import Path
import stat
import struct

from mac_paid_devnet_genesis import RELEASE_PROFILE_SHA256, genesis_terms, check_smollm2_opening
from paid_archive_file import read_public
from paid_devnet_archival_readback import readback
from protected_claim_observation import require, unsigned


def original_plan(genesis, plan, manifest):
    require(len(genesis) == 99814 and hashlib.sha256(genesis).hexdigest() == manifest["manifestSha256"],
            "incorrect short-Court genesis")
    magic, version, full, recovery = struct.unpack_from("<8sIQQ", genesis)
    require(magic in (b"MSKPDV04", b"MSKPDW04") and version == 1 and (full, recovery) == (16, 40)
            and full == unsigned(manifest["fullDaa"]) and recovery == unsigned(manifest["recoveryDaa"])
            and genesis[28:60].hex() == RELEASE_PROFILE_SHA256, "unexpected predecessor profile")
    # Short-Court Borsh: fixed header, economics digest and isolation nonce commitment.
    raw = genesis[124:124+10520]
    digest = hashlib.sha3_512(b"MISAKA/private/TB1/isolated-bootstrap/v1" + raw).hexdigest()
    require(plan["planBorshHex"] == raw.hex() and digest == plan["planId"] == manifest["predecessorPlan"],
            "predecessor plan differs from genesis")
    nonce = genesis[60:124]
    require(any(nonce), "empty genesis isolation commitment")
    predecessors = [raw[64+i*2592:64+(i+1)*2592] for i in range(4)]
    remaining = [genesis[i:i+2592] for i in range(10644, 85812, 2592)]
    expected, terms = genesis_terms(nonce, predecessors, remaining[0], remaining[1:17],
                                    remaining[17:21], remaining[21:25], remaining[25:29])
    require(raw == expected and genesis[28:85812] == terms, "unexpected predecessor terms")
    check_smollm2_opening(genesis[85812:])
    return digest, recovery


def layout(home, index, seen):
    node = home / f"node-{index}"
    keys = node / "keys"
    seat = keys / "tb1-predecessor"
    try:
        for folder in (node, keys):
            if not stat.S_ISDIR(folder.lstat().st_mode):
                return "unexpected-directory"
        if (keys / "predecessor.seed").is_symlink() or (keys / "predecessor.seed").exists():
            return "legacy-or-mixed-layout"
        mode = seat.lstat().st_mode
        if not stat.S_ISDIR(mode) or mode & 0o077:
            return "invalid-custody"
        if any(p.name == "committee-seat.json" or p.name.endswith(".secret.json") for p in seat.iterdir()):
            return "ambiguous-seat"
        meta = (seat / "signing.seed").lstat()
    except FileNotFoundError:
        return "missing-seat"
    identity = meta.st_dev, meta.st_ino
    if (not stat.S_ISREG(meta.st_mode) or meta.st_mode & 0o077 or meta.st_nlink != 1
            or meta.st_size != 32 or identity in seen):
        return "invalid-seat"
    seen.add(identity)
    return "metadata-only"


def assess(home, snapshot, manifest, plan, genesis):
    point = snapshot["checkpoint"]
    require(manifest["network"] == "devnet-1" and manifest["build"]["privateIntegrationConfig"] is True
            and point["genesis"] == manifest["genesis"] and point["params"] == manifest["consensusParamsId"]
            and point["schedule"] == manifest["consensusScheduleId"], "archive and predecessor differ")
    plan_id, recovery = original_plan(genesis, plan, manifest)
    seen = set()
    seats = [layout(home, i, seen) for i in range(1, 5)]
    reasons = []
    if snapshot["comparedShutdownIdentities"] is not True:
        reasons.append("shutdown-identities-not-pinned")
    if unsigned(point["daa"]) < recovery:
        reasons.append("selected-parent-before-recovery")
    if seats != ["metadata-only"] * 4:
        reasons.append("signer-layout-unavailable")
    return dict(status="BLOCKED" if reasons else "LIVE_CHECKS_REQUIRED", reasons=reasons,
                block=point["block"], selectedDaa=point["daa"], recoveryDaa=recovery,
                predecessorPlan=plan_id, seatLayout=seats, liveEligibilityChecked=False,
                signingAuthorized=False, originalJournalsVerified=False, gc2BootstrapVerified=False)


def preflight(home):
    snapshot = readback(home)

    return assess(home, snapshot, json.loads(read_public(home, "inspection.json", 1 << 20))["manifest"],
                  json.loads(read_public(home, "predecessor-plan.json", 32768)),
                  read_public(home, "paid-genesis-short-court.borsh", 99814))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    report = preflight(parser.parse_args().directory)
    print(json.dumps(report, indent=2))
    raise SystemExit(2 if report["status"] == "BLOCKED" else 0)
