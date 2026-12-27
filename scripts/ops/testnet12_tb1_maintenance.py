"""Read-only guard for planned T12 seat outages. Never signal or restart a process.

The committee view covers the selected cohort, not independent resident
leases. A missing read, tentative successor or open lease cannot establish a
maintenance window. The observation is single-use and never a signing permit.
"""
from contextlib import closing
import json
from pathlib import Path
import subprocess
import time

from testnet12_ordinary_service import PORTS, listener
from misaka_wrpc_json import WsRpc
from palw_fleet_pin import identity, selected
from testnet12_public_fence_preflight import IDENTITY, digest64, uint, unique_object
from testnet12_reopen import boundary


class MaintenanceHold(ValueError):
    """A locally generated hold reason, safe to include in a build log."""


def require(condition, reason):
    if not condition:
        raise MaintenanceHold(reason)


def _read(rpc, name, key, daa):
    row = rpc.call("getPalwFenceSchedule", dict(view=name, key=key))
    require(row["available"] is True and row["found"] is True
            and uint(row["nowDaa"]) and row["nowDaa"] == daa,
            "TB1 maintenance hold: missing or moving " + name)
    return json.loads(row["viewJson"], object_pairs_hook=unique_object)


def _cohort(doc, at):
    daa = at["daa"]
    require(doc["kind"] == "palwTb1Committee" and uint(doc["version"]) and doc["version"] == 1
            and doc["network"] == "testnet-12" and doc["selectedTip"] == at["block"]
            and uint(doc["nowDaa"]) and doc["nowDaa"] == daa
            and uint(doc["selectedTipBlueScore"]) and doc["selectedTipBlueScore"] == at["blue"],
            "TB1 maintenance hold: committee point changed")
    first, current = doc["initialRecovery"], doc["currentGeneration"]
    require(doc["bootstrapPreparation"]["state"] in ("inactive", "absent", "prepared"),
            "TB1 maintenance hold: bootstrap status unknown")
    if first["state"] in ("inactive", "absent"):
        require(current is None and doc["bootstrapPreparation"]["state"] in ("inactive", "absent"),
                "TB1 maintenance hold: unresolved bootstrap preparation")
        return
    require(first["state"] == "authorized" and first.get("profile") == "commonBondDuties"
            and isinstance(current, dict) and current.get("signingAuthorized") is False
            and digest64(current.get("assignment")) and uint(current.get("generation")),
            "TB1 maintenance hold: active legacy or unavailable generation")
    # An EXEC freeze or joint Ready does not close PANEL or ROLE. Even
    # beyond all three deadlines an accepted successor may be about to start.
    require(current["stage"] in ("RoleExpired", "CertificateExpired", "ScheduleRefused", "SuccessorExpired"),
            "TB1 maintenance hold: generation exchange or handover still open")
    end = current.get("exchangeUntilExclusiveDaa")
    role = current.get("roleDeadlineExclusiveDaa")
    require(uint(end) and uint(role) and 0 < role <= end <= daa,
            "TB1 maintenance hold: incomplete or unexpired EXEC/PANEL/ROLE window")


def require_quiet(rpc, *, expected=None, owner=None):
    """Re-read the selected post-state on this service's own connection."""
    before = identity(rpc)
    require(before["genesis"] == IDENTITY["genesis"] and (owner is None or owner == before),
            "TB1 maintenance hold: wrong service identity")
    cut = boundary(rpc)
    at = selected(rpc, cut["sink"])
    point = dict(block=at["block"], daa=at["daa"], virtual=cut["virtualDaa"], parents=cut["parents"])
    require(cut["importState"]["importSessionEpoch"] == before["importEpoch"]
            and cut["virtualDaa"] >= at["daa"] and (expected is None or expected == point),
            "TB1 maintenance hold: changed stop point")
    _cohort(_read(rpc, "tb1-committee", "", at["daa"]), at)
    name = "minimal-resident-state-v1"
    row = _read(rpc, name, at["block"], at["daa"])
    require(row["kind"] == name and uint(row["version"]) and row["version"] == 1
            and row["readOnly"] is True and row["found"] is True and row["selectedBlock"] == at["block"]
            and row["selectedDaa"] == str(at["daa"]) and row["selectedBlue"] == str(at["blue"])
            and row["importEpoch"] == str(before["importEpoch"]) and row["genesis"] == before["genesis"]
            and row["consensusParamsId"] == before["params"] and row["consensusScheduleId"] == before["schedule"]
            and digest64(row["nativePostStateRoot"]) and row["state"]["activeLeasesComplete"] is True
            and row["state"]["activeLeases"] == [],
            "TB1 maintenance hold: unresolved or active resident duties")
    require(identity(rpc) == before and boundary(rpc) == cut,
            "TB1 maintenance hold: selected state or import changed")


def _running(unit):
    raw = subprocess.check_output(["systemctl", "show", unit,
                                   "--property=ActiveState,MainPID,InvocationID,ExecMainStartTimestampMonotonic"],
                                  text=True, timeout=3)
    state = dict(line.split("=", 1) for line in raw.splitlines())
    pid = int(state["MainPID"])
    require(state["ActiveState"] == "active" and pid > 1 and state["InvocationID"]
            and int(state["ExecMainStartTimestampMonotonic"]) > 0, "TB1 maintenance hold: unstable unit")
    return state, listener(Path("/proc") / str(pid), PORTS[unit])


def before_build_stop(unit):
    started = time.monotonic()
    service = _running(unit)
    with closing(WsRpc(port=PORTS[unit], timeout=3)) as rpc:
        require_quiet(rpc)
    require(_running(unit) == service and time.monotonic() - started < 5,
            "TB1 maintenance hold: service changed or observation expired")
