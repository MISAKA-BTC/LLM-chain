"""Read-only T12 Wallet reconnects bracketed by two ordinary fleet observations."""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import time

from testnet12_ordinary_service import PORTS, match_services
from testnet12_public_fence_preflight import require, selected_snapshot, uint, unique_object
from palw_fleet_pin import observe


def nanos(at):
    delta = at - datetime(1970, 1, 1, tzinfo=timezone.utc)
    return ((delta.days * 86400 + delta.seconds) * 1000000 + delta.microseconds) * 1000


def verify(before, after, report, probes, *, source, binary, sdk):
    result = match_services(before, after, report, source=source, binary=binary)
    start, _, _ = selected_snapshot(report["before"])
    end, _, _ = selected_snapshot(report["after"])
    cp = report["before"]["checkpoint"]
    require(set(probes) == set(PORTS), "expected one Wallet probe per service")
    for key, width in (("revision", 40), ("wasm", 64), ("js", 64)):
        require(re.fullmatch("[0-9a-f]{%d}" % width, sdk[key]) and int(sdk[key], 16), "invalid SDK pin")
    for unit, probe in probes.items():
        svc = before[unit]["service"]
        require(probe["networkId"] == "testnet-12" and probe["diagnosticOnly"] is True
                and all(probe[k] == sdk[k] for k in ("revision", "js", "wasm")), "wrong Wallet build or network")
        require(probe["peer"] == sha256(svc["peer"].encode()).hexdigest(), "wrong Wallet peer")
        require(uint(probe["started"]) and uint(probe["finished"])
                and nanos(start) < probe["started"] < probe["finished"] < nanos(end), "outside observation")
        require([r["encoding"] for r in probe["reads"]] == ["SerdeJson", "Borsh"], "missing transport")
        for read in probe["reads"]:
            require(read["transitions"] == ["connect", "disconnect"] * 2
                    and len(read["samples"]) == 2, "incomplete reconnect")
            for sample in read["samples"]:
                score = sample["virtualDaa"]
                require(sample["sink"] == cp["block"] and isinstance(score, str)
                        and re.fullmatch("[1-9][0-9]{0,19}", score) and uint(int(score))
                        and int(score) >= cp["daa"], "invalid Wallet tip")
    return dict(result, clientCommit=sdk["revision"], verifiedConnections=16,
                selectedDaa=cp["daa"], block=cp["block"], accountScan=False)


def collect(endpoints, services, sdk_dir, *, source, binary, sdk):
    """Pass unit -> (open JSON RPC, loopback JSON port, loopback Borsh port) and a service reader."""
    require(set(endpoints) == set(PORTS), "missing service endpoint")
    script = Path(__file__).resolve().parents[2] / "wasm/tests/t12-wallet-reconnect.cjs"
    clients = [endpoints[u][0] for u in PORTS]
    before = services()

    def run(unit):
        _, j, b = endpoints[unit]
        peer = sha256(before[unit]["service"]["peer"].encode()).hexdigest()
        started = time.time_ns()
        raw = subprocess.check_output(["node", str(script), str(sdk_dir), sdk["revision"], sdk["js"],
                                       sdk["wasm"], peer, str(j), str(b)], timeout=100)
        return unit, dict(json.loads(raw, object_pairs_hook=unique_object), started=started, finished=time.time_ns())

    with ThreadPoolExecutor(4) as pool:
        def snapshot():
            tip = clients[0].call("getBlockDagInfo")["sink"]
            return observe(clients, tip, map_peers=pool.map, include_selected_daa=True)
        left = snapshot()
        probes = dict(pool.map(run, PORTS))
        right = snapshot()
    after = services()
    report = dict(before=left, after=right)
    result = verify(before, after, report, probes, source=source, binary=binary, sdk=sdk)
    return dict(result=result, before=before, after=after, report=report, probes=probes)
