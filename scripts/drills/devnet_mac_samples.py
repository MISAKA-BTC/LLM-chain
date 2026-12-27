"""Sample a running eight-node private Devnet, once per 15 seconds, without changing it."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import ctypes
import json
import os
from pathlib import Path
import re
import subprocess
import time

from misaka_wrpc_json import WsRpc
from protected_claim_observation import require


class Usage(ctypes.Structure):
    # Darwin sys/resource.h, struct rusage_info_v2.
    _fields_ = [("uuid", ctypes.c_uint8*16)] + [(key, ctypes.c_uint64) for key in (
        "user", "system", "idle", "interrupts", "pageins", "wired", "rss", "footprint", "start", "exit",
        "childUser", "childSystem", "childIdle", "childInterrupts", "childPageins", "childElapsed",
        "diskRead", "diskWrite")]


def usage(library, pid):
    row = Usage()
    require(ctypes.sizeof(row) == 160 and library.proc_pid_rusage(pid, 2, ctypes.byref(row)) == 0
            and row.start > 0 and not row.exit, "node process unavailable")
    return row


def read(path):
    return json.loads(path.read_bytes())


def point(library, profile, entry):
    pid, identity, port = entry
    try:
        start = usage(library, pid)
        with closing(WsRpc(port=port, timeout=3)) as rpc:
            status = rpc.call("getPalwNodeStatus", {})
            info = rpc.call("getInfo", {})
            require(status["genesisHash"] == profile["genesis"] and info["p2pId"] == identity
                    and all(status[k] == profile[k] for k in ("consensusParamsId", "consensusScheduleId")),
                    "different node or genesis")
            dag = rpc.call("getBlockDagInfo", {})
            require(dag["network"] == "devnet-1", "wrong network")
            block = rpc.call("getBlock", dict(hash=dag["sink"], includeTransactions=False))["block"]
            h, meta = block["header"], block["verboseData"]
            require(meta["isChainBlock"] is True and h["hash"] == dag["sink"] == meta["hash"], "tip changed")
            metrics = rpc.call("getMetrics", dict(processMetrics=False, connectionMetrics=False,
                               bandwidthMetrics=True, consensusMetrics=True, storageMetrics=False, customMetrics=False))
            bandwidth, consensus = metrics["bandwidthMetrics"], metrics["consensusMetrics"]
            after = rpc.call("getBlockDagInfo", {})
            require(after["sink"] == dag["sink"] and after["virtualDaaScore"] == dag["virtualDaaScore"]
                    and start.start == usage(library, pid).start, "sample changed")
            return dict(pid=pid, peer=identity, synced=info["isSynced"], epoch=status["importSessionEpoch"],
                        sink=h["hash"], parent=meta["selectedParentHash"], state=h["palwStateRoot"],
                        utxo=h["utxoCommitment"], blue=h["blueScore"], daa=h["daaScore"],
                        virtual=dag["virtualDaaScore"], timestamp=h["timestamp"], birth=start.start,
                        diskRead=start.diskRead, diskWrite=start.diskWrite, p2pRx=bandwidth["p2pBytesRx"],
                        p2pTx=bandwidth["p2pBytesTx"], mass=consensus["nodeMassProcessedCount"],
                        mempool=consensus["networkMempoolSize"])
    except (OSError, RuntimeError, KeyError, TypeError, ValueError) as exc:
        return dict(issue=type(exc).__name__, pid=pid)


def entries(runtime, active):
    rows = []
    for i, (pid, peer) in enumerate(zip(active["pids"], active["peers"], strict=True), 1):
        cfg = read(runtime/f"node-{i}.json")
        port, = [int(m[1]) for arg in cfg["argv"]
                 if (m := re.fullmatch(r"--rpclisten-json=127\.0\.0\.1:(\d+)", arg))]
        require(type(pid) is int and cfg["pid"] == pid > 1 and "--paid-devnet-node" in cfg["argv"]
                and Path(cfg["argv"][0]).name == "misaka-rfc12-private-node"
                and 0 < port < 65536, "wrong private node configuration")
        rows.append((pid, peer, port))
    require(len(rows) == 8 and all(len(set(v)) == 8 for v in zip(*rows)), "duplicate or missing node")
    return rows


def collect(root, output):
    profile, runtime = read(root/"after.json"), root/"runtime"
    require(profile["network"] == "devnet-1" and profile["build"]["privateIntegrationClock"] is True
            and not output.resolve().is_relative_to(root.resolve()), "expected separate private evidence")
    active = read(runtime/"active.json")
    nodes = entries(runtime, active)
    library = ctypes.CDLL("/usr/lib/libproc.dylib")
    births = {i: usage(library, i).start for i in active["pids"]}
    with output.open("x") as stream, ThreadPoolExecutor(8) as pool:
        while not (runtime/"stopped.json").exists() and time.monotonic() < active["end"]:
            begin = time.monotonic()
            processes = {}
            for line in subprocess.check_output(["ps", "-p", ",".join(map(str, births)),
                                                 "-o", "pid=,rss=,time=,comm="], text=True).splitlines():
                pid, rss, cpu, command = line.split(None, 3)
                processes[pid] = dict(time=cpu, rssKiB=int(rss), exe=Path(command).name)
            results = list(pool.map(lambda entry: point(library, profile, entry), nodes))
            if any(n["birth"] != births[n["pid"]] for n in results if "birth" in n):
                raise ValueError("PID reused")
            print(json.dumps(dict(monotonic=begin, genesis=profile["genesis"], processes=processes,
                                  nodes=results), separators=(",", ":")), file=stream, flush=True)
            time.sleep(max(0, 15-(time.monotonic()-begin)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    collect(args.root, args.output)
