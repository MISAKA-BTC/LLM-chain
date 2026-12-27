"""Preconnected ordinary service guard. Explicit stop mode only, no start or retry."""
from contextlib import closing
from hashlib import sha256
import signal
import subprocess
import sys
import time
import zipfile

import testnet12_mad2_unit as service
from testnet12_mad2_stop_reconcile import generation
from testnet12_mad2_handoff import OrdinaryReview, same
from testnet12_mad2_payments import canonical, document, require
from testnet12_mad2_window_worker import Reader, tip
from testnet12_ordinary_service import PORTS, observation
from testnet12_tb1_maintenance import require_quiet
from testnet12_ordinary_launcher import live_arguments, NEW


def emit(row):
    print(canonical(row).decode(), flush=True)


def receive():
    raw = sys.stdin.buffer.readline(65537)
    require(raw.endswith(b"\n") and len(raw) <= 65536, "invalid guard command")
    return document(raw)


def check(unit, state, before, reader, expected):
    require(same(service.observe(unit, integrated=False), state), "service changed")
    pid, args = live_arguments(unit, NEW)
    require(pid == state["pid"] and same(observation(unit, pid, args), before["service"]),
            "changed process or RPC owner")
    point = reader.read("scan", None)
    require(expected is None or same(point, expected), "expired stop point")
    require(same(service.observe(unit, integrated=False), state), "service changed during scan")
    return point


def guard(unit, state, before, reader, mode):
    binding = sha256(canonical(before)).hexdigest()
    request = receive()
    require(set(request) == {"binding", "point"} and request["binding"] == binding,
            "different pre-stop service")
    require(mode == "inspect" or request["point"] is not None, "missing stop point")
    initial = generation(unit)
    point = check(unit, state, before, reader, request["point"])
    if mode == "stop":
        require_quiet(reader.rpc, expected=point, owner=reader.who)
    token = sha256(canonical([unit, state, binding, point, mode, initial])).hexdigest()
    start = time.monotonic()
    emit(dict(unit=unit, binding=binding, point=point, token=token, generation=initial))
    if mode == "inspect":
        return
    require(mode == "stop" and receive() == dict(stop=token), "missing stop acknowledgement")
    check(unit, state, before, reader, point)
    require_quiet(reader.rpc, expected=point, owner=reader.who)
    require(generation(unit) == initial, "changed start before stop")
    require(time.monotonic()-start < 5, "expired stop acknowledgement")
    boot = initial["bootSha256"]
    subprocess.run(["systemctl", "stop", unit], check=True, stdin=subprocess.DEVNULL, timeout=300)
    props = subprocess.check_output(["systemctl", "show", unit,
                                    "--property=ActiveState,MainPID,ExecMainStatus,Result,InactiveEnterTimestampMonotonic"],
                                    text=True)
    row = dict(line.split("=", 1) for line in props.splitlines())
    require([row[k] for k in ("ActiveState", "MainPID", "ExecMainStatus", "Result")] ==
            ["inactive", "0", "0", "success"] and int(row["InactiveEnterTimestampMonotonic"]) > 0,
            "normal stop unconfirmed")
    emit(dict(unit=unit, token=token, bootSha256=boot, stoppedSince=row["InactiveEnterTimestampMonotonic"]))


def main():
    signal.alarm(900)
    with zipfile.ZipFile(sys.argv[0]) as source:
        cfg = document(source.read("policy.json"))
    unit = cfg["unit"]
    require(unit in PORTS and cfg["mode"] in ("inspect", "stop"), "invalid stop policy")
    state = service.observe(unit, integrated=False)
    require(state["pid"] > 1 and state["generation"], "missing service")
    before = OrdinaryReview(unit, cfg["node"]).before
    require(sha256(before["service"]["peer"].encode()).hexdigest() == cfg["peer"], "different peer")
    with closing(tip.WsRpc(port=PORTS[unit], timeout=10)) as rpc:
        reader = Reader(rpc, cfg["peer"])
        emit(dict(ready=cfg["peer"], binding=sha256(canonical(before)).hexdigest()))
        guard(unit, state, before, reader, cfg["mode"])


if __name__ == "__main__":
    main()
