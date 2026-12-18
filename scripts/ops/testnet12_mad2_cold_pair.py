"""Capture an already stopped ordinary T12 seat or recheck its original stop."""
from hashlib import sha256
import os
from pathlib import Path
import re
import subprocess
import sys
import zipfile

import testnet12_mad2_unit as service
import testnet12_recovery_pair as recovery
from testnet12_mad2_payments import canonical, document, private_directory, require
from testnet12_mad2_stopped_match import check_pair, launch

cold = recovery.cold
BASE = Path("/root/palw-update-7ad4e4638.prep")


def inspect(unit):
    require(unit in service.PINS and document((cold.ROOT / "before.json").read_bytes())["unit"] == unit,
            "wrong host")
    launch.check_file(launch.NEW / "start-candidate", service.PINS[unit][1])
    if BASE.exists() or BASE.is_symlink():
        private_directory(BASE)
    return service.observe(unit, integrated=False)


def run(unit, action, script, previous=None):
    require(action in ("inspect", "capture", "recheck") and (previous is not None) == (action == "recheck"),
            "invalid backup action")
    state = inspect(unit)
    if action == "inspect":
        return dict(unit=unit, pid=state["pid"], effectiveSha256=state["effectiveSha256"])
    require(state["pid"] == 0, "service still running")
    stopped = cold.stopped(unit, cold.DB)
    if action == "capture":
        require(sha256(script).hexdigest() == "d9c2706a6ce67c80e95396171565dde21d67b0ae25eb32ba5ad4746c52cc7334",
                "unexpected seat backup script")
        output = subprocess.check_output(["/bin/bash", "-s", "--", unit, "7ad4e4638"],
                                            input=script).decode().removesuffix("\n").split("\n")
        require(len(output) in (1, 2), "unexpected backup output")
        seat = Path(output[0])
        require(seat.parent == BASE and re.fullmatch(r"stopped-seat\.[a-zA-Z0-9]{8}", seat.name),
                "unexpected seat directory")
        private_directory(BASE)
        if len(output) == 2:
            require(re.fullmatch(r"ledger SHA256: [0-9a-f]{64}", output[1])
                    and output[1].split()[-1] == recovery.sha(seat / "host-ledger/host-ledger-v1"),
                    "unexpected ledger digest")
        require(cold.stopped(unit, cold.DB) == stopped, "changed during seat capture")
        floor = (64 if unit == "misaka-t12-seat5.service" else 12) << 30
        db, receipt = cold.capture(unit, cold.DB, BASE, floor)
        manifest = receipt["manifestSha256"]
    else:
        check_pair(unit, previous["pair"], previous["pin"])
        require(all(Path(previous[k]).name == previous[k] for k in ("db", "seat")), "expected basenames")
        db, seat = BASE / previous["db"], BASE / previous["seat"]
        manifest = previous["pair"]["manifestSha256"]
    require(db.parent == seat.parent == BASE and re.fullmatch(r"stopped-database\.[a-z0-9_]{8}", db.name)
            and re.fullmatch(r"stopped-seat\.[a-zA-Z0-9]{8}", seat.name), "foreign backup location")
    pair = recovery.verify(unit, db, seat, manifest, expected=None, source=launch.CANDIDATE)
    pin = previous["pin"] if previous else pair["pairSha256"]
    check_pair(unit, pair, pin)
    require(cold.stopped(unit, cold.DB) == stopped and inspect(unit) == state, "different stop")
    result = dict(db=db.name, seat=seat.name, pair=pair, pin=pin)
    require(previous is None or canonical(previous) == canonical(result), "backup changed")
    return result


if __name__ == "__main__":
    os.umask(0o077)
    with zipfile.ZipFile(sys.argv[0]) as archive:
        request = document(archive.read("policy.json"))
        script = archive.read("seat.sh")
    print(canonical(run(script=script, **request)).decode())
