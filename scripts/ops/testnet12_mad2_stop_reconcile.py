"""Read-only T12 inspection after an interrupted stop, before any override installation."""
from hashlib import sha256
import os
from pathlib import Path
import subprocess
import sys
import zipfile

from testnet12_mad2_cold_pair import cold, inspect, launch, service
from testnet12_mad2_payments import canonical, document, require
from testnet12_mad2_stopped import NODE


def generation(unit):
    require(unit in service.PINS, "unknown unit")
    raw = subprocess.check_output(["systemctl", "show", unit,
                                   "--property=ActiveEnterTimestampMonotonic,ExecMainStartTimestampMonotonic"],
                                  text=True)
    props = dict(line.split("=", 1) for line in raw.splitlines())
    start = int(props["ExecMainStartTimestampMonotonic"])
    active = int(props["ActiveEnterTimestampMonotonic"])
    require(active > 0 and start > 0, "missing start history")
    boot = sha256(Path("/proc/sys/kernel/random/boot_id").read_bytes()).hexdigest()
    return dict(bootSha256=boot, activeSince=active, execSince=start)


def observe(unit, expected):
    state = inspect(unit)
    override = service.ordinary.ROOT / (unit + ".d") / service.OVERRIDE
    require(not os.path.lexists(service.START) and not os.path.lexists(override), "installation already started")
    require(generation(unit) == expected, "different boot or start")
    launch.source_inputs(unit, launch.CANDIDATE, NODE)
    if state["pid"]:
        running = launch.inspect_running(unit, launch.CANDIDATE, NODE)
        info = dict(status="running", binding=sha256(canonical(running)).hexdigest())
    else:
        stopped = cold.stopped(unit, cold.DB)
        epoch = stopped["InactiveEnterTimestampMonotonic"]
        require(stopped["bootSha256"] == expected["bootSha256"] and int(epoch) > expected["activeSince"],
                "unrelated stop")
        info = dict(status="stopped", stoppedSince=epoch)
    require(generation(unit) == expected and inspect(unit) == state, "service changed during reconciliation")
    return dict(unit=unit, generation=expected, startAuthorized=False, **info)


def reconcile(checked, confirmed, readings, receipt):
    require(set(checked) == set(readings) == set(service.PINS) and set(confirmed) <= set(checked),
            "incomplete fleet")
    stopped, running, unresolved = [], [], []
    for unit, row in readings.items():
        prior = checked[unit]
        require(row["unit"] == prior["unit"] == unit and row["generation"] == prior["generation"]
                and row["startAuthorized"] is False, "wrong generation")
        if row["status"] == "running":
            require(unit not in confirmed and row["binding"] == prior["binding"], "unexpected running generation")
            running.append(unit)
            continue
        require(row["status"] == "stopped" and int(row["stoppedSince"]) > prior["generation"]["activeSince"],
                "invalid stop")
        if unit not in confirmed:
            unresolved.append(unit)
            continue
        ack = confirmed[unit]
        require(ack["unit"] == unit and ack["receipt"] == receipt and ack["token"] == prior["token"]
                and ack["bootSha256"] == prior["generation"]["bootSha256"]
                and ack["stoppedSince"] == row["stoppedSince"], "different stop receipt")
        stopped.append(unit)
    return dict(stopped=sorted(stopped), running=sorted(running), stoppedWithoutReply=sorted(unresolved),
                retryAllowed=False, startAuthorized=False, deploymentAuthorized=False)


if __name__ == "__main__":
    with zipfile.ZipFile(sys.argv[0]) as archive:
        cfg = document(archive.read("policy.json"))
    print(canonical(observe(**cfg)).decode())
