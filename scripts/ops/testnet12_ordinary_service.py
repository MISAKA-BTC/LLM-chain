"""Correlate an ordinary T12 unit with its loopback listeners and local peer, read only."""
from contextlib import closing
from hashlib import sha256
import os
import re
import json
from pathlib import Path
import sys

sys.path.append(str(Path(__file__).resolve().parents[1] / "drills"))
from misaka_wrpc_json import WsRpc
from palw_fleet_pin import identity
import testnet12_public_fence_preflight as gate

PORTS = {"misaka-t12-node0.service": 26314, "misaka-t12-seat5.service": 26344,
         "misaka-t12-seat7.service": 26354, "kaspad-t12.service": 35354}


def listener(proc, port):
    rows = [line.split() for line in (proc / "net/tcp").read_text().splitlines()[1:]]
    inodes = [row[9] for row in rows if row[1] == f"0100007F:{port:04X}" and row[3] == "0A"]
    gate.require(len(inodes) == 1, "missing or ambiguous RPC listener")
    expected = f"socket:[{inodes[0]}]"
    for fd in (proc / "fd").iterdir():
        try:
            if os.readlink(fd) == expected:
                return inodes[0]
        except FileNotFoundError:
            continue
    raise ValueError("RPC listener is not owned by the service")


def observation(unit, pid, args):
    return profile_observation(unit, pid, args, gate.IDENTITY)


def profile_observation(unit, pid, args, expected):
    gate.require(set(expected) == set(gate.IDENTITY) and expected["genesis"] == gate.IDENTITY["genesis"],
                 "unexpected chain")
    proc = Path("/proc") / str(pid)
    port = PORTS[unit]
    for mode, n in (("json", port), ("borsh", port-1)):
        prefix = f"--rpclisten-{mode}".encode()
        gate.require([a for a in args if a.partition(b"=")[0] == prefix] ==
                     [prefix + f"=127.0.0.1:{n}".encode()], "unexpected RPC endpoint")
    roots = [os.fsdecode(a.partition(b"=")[2]) for a in args if a.partition(b"=")[0] == b"--appdir"]
    gate.require(len(roots) == 1 and os.path.isabs(roots[0]) and Path(roots[0]).is_dir()
                 and not any(a.partition(b"=")[0] == b"--rocksdb-wal-dir" for a in args),
                 "storage layout requires separate review")
    root = Path(roots[0]).resolve(strict=True)
    boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
    start = (proc / "stat").read_text().rsplit(")", 1)[1].split()[19]
    sockets = [listener(proc, p) for p in (port, port-1)]
    with closing(WsRpc(port=port)) as rpc:
        peer = identity(rpc)
        server = rpc.call("getServerInfo")
    gate.require(all(peer[k] == v for k, v in expected.items()) and gate.uint(peer["importEpoch"])
                 and server["networkId"] == "testnet-12" and server["isSynced"] is True, "wrong service profile")
    epoch = ":".join([boot, str(pid), start, *sockets])
    return dict(peer=peer["peer"], importEpoch=peer["importEpoch"], generationSha256=sha256(epoch.encode()).hexdigest(),
                appdirSha256=sha256(os.fsencode(root)).hexdigest(), externalWalOverride=False,
                archivalFlag=b"--archival" in args, jsonAndBorshOwned=True)


def match_services(before, after, report, *, source, binary, recovery_launchers=None):
    """Bind the two sets of local observations to both ends of a four-peer read."""
    from testnet12_ordinary_launcher import CANDIDATE, MANIFEST, ORIGINAL, TEMPLATES, previous
    gate.require(set(before) == set(after) == set(PORTS)
                 and json.dumps(before, sort_keys=True, allow_nan=False) == json.dumps(after, sort_keys=True, allow_nan=False), "service set changed")
    gate.require(source in (ORIGINAL, CANDIDATE) and re.fullmatch("[0-9a-f]{64}", binary) and int(binary, 16)
                 and (source == ORIGINAL) == (binary == previous.NODE), "wrong release pin")
    recovered = recovery_launchers is not None
    if recovered:
        gate.require(source == ORIGINAL and isinstance(recovery_launchers, dict)
                     and set(recovery_launchers) == set(PORTS)
                     and all(isinstance(pin, str) and re.fullmatch("[0-9a-f]{64}", pin)
                             and int(pin, 16) and pin not in TEMPLATES.values()
                             for pin in recovery_launchers.values())
                     and len(set(recovery_launchers.values())) == len(PORTS), "invalid recovery launcher pins")
    expected = {}
    mismatch = []
    for unit, row in before.items():
        gate.require(row["unit"] == unit and row["sourceCommit"] == source and row["binarySha256"] == binary
                     and row["profileSha256"] == gate.PROFILE_SHA256 and row["declarationsSha256"] == MANIFEST
                     and row["argumentsMatched"] is True and row["diagnosticOnly"] is True
                     and row.get("recoveredLauncher", False) is recovered, "mixed service identity")
        if recovered:
            gate.require(row["launcherSha256"] == recovery_launchers[unit]
                         and row.get("snapshotVerified") is False, "wrong recovery launcher or snapshot claim")
        elif source == ORIGINAL:
            gate.require(row["launcherSha256"] == TEMPLATES[unit], "mixed service identity")
        svc = row["service"]
        gate.require(svc["jsonAndBorshOwned"] is True and svc["externalWalOverride"] is False
                     and gate.uint(svc["importEpoch"]) and type(svc["archivalFlag"]) is bool
                     and all(re.fullmatch("[0-9a-f]{64}", svc[k]) and int(svc[k], 16)
                             for k in ("generationSha256", "appdirSha256")), "invalid local service read")
        gate.require(row["inheritedCheckpointMismatch"] is (unit == "kaspad-t12.service" and source == ORIGINAL and not recovered), "missing checkpoint status")
        if row["inheritedCheckpointMismatch"]:
            mismatch.append(unit)
        expected[svc["peer"]] = svc["importEpoch"]
    t0, peers, _ = gate.selected_snapshot(report["before"])
    t1, final, _ = gate.selected_snapshot(report["after"])
    gate.require(t0 <= t1 and peers == final == expected
                 and report["before"]["checkpoint"] == report["after"]["checkpoint"], "different selected fleet")
    mode = {"recoveredLauncher": True, "snapshotVerified": False} if recovered else {}
    return dict(matchedUnits=len(before), checkpointMismatches=sorted(mismatch), sourceCommit=source,
                binarySha256=binary, diagnosticOnly=True, activationAllowed=False, deploymentAuthorized=False, **mode)
