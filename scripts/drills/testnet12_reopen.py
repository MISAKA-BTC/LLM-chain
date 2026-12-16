"""Read-only comparisons on an isolated, quiescent copy of a stopped ledger.

Kernel and reward state use virtual DAA. The selected header commits its
parent state. These are different observations even if DAA happens to match.
"""
from collections import Counter
import hashlib
import json
import re
import struct

from testnet12_offline_db_migration import economic_snapshot, exact_hex, need, obligation_snapshot


def wire_bytes(value):
    need(type(value) is str and re.fullmatch(r"(?:[0-9a-f]{2})*", value) is not None, "invalid row encoding")
    return bytes.fromhex(value)


def kernel_rows(rpc, virtual_daa):
    cursor = dict(hasCursor=False, afterTable=0, afterKey="")
    identity = previous = None
    rows = []
    while True:
        page = rpc.call("getPalwKernelRows", dict(maxBytes=32768, **cursor))
        need(page["available"] is True and type(page["more"]) is bool, "Kernel rows unavailable")
        current = {k: page[k] for k in ("tipDaa", "ledgerRoot", "auxRoot", "header", "totalRows")}
        need(type(current["tipDaa"]) is int and current["tipDaa"] == virtual_daa
             and type(current["totalRows"]) is int and current["totalRows"] >= 0
             and identity in (None, current), "Kernel snapshot changed")
        if identity is None:
            for key in ("ledgerRoot", "auxRoot"):
                exact_hex(current[key], 128, key)
            need(wire_bytes(current["header"]), "missing Kernel header")
            identity = current
        for row in page["rows"]:
            need(type(row["table"]) is int and 0 <= row["table"] < 256, "invalid table number")
            index = row["table"], wire_bytes(row["key"])
            wire_bytes(row["row"])
            need(previous is None or previous < index, "duplicate or unordered Kernel row")
            previous = index
            rows.append(row)
        total = identity["totalRows"]
        if not page["more"]:
            need(len(rows) == total, "missing Kernel rows")
            break
        need(page["rows"] and len(rows) < total and type(page["nextTable"]) is int
             and (page["nextTable"], wire_bytes(page["nextKey"])) == previous, "invalid Kernel cursor")
        cursor = dict(hasCursor=True, afterTable=page["nextTable"], afterKey=page["nextKey"])
    # PalwKernelRouteV1::aux_root. Rows below 32 belong to a different ledger.
    aux = hashlib.blake2b(key=b"misaka-palw/kernel-route/aux-root/v1")
    aux.update(struct.pack("<Q", sum(r["table"] >= 32 for r in rows)))
    for row in rows:
        if row["table"] >= 32:
            aux.update(bytes([row["table"]]))
            for field in ("key", "row"):
                value = wire_bytes(row[field])
                aux.update(struct.pack("<I", len(value)))
                aux.update(value)
    need(aux.hexdigest() == identity["auxRoot"], "Kernel aux root mismatch")
    payload = json.dumps(rows, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()
    return dict(**identity, rows=rows, rowsSha256=hashlib.sha256(payload).hexdigest())


def boundary(rpc):
    dag = rpc.call("getBlockDagInfo")
    status = rpc.call("getPalwNodeStatus")
    imp = {k: status[k] for k in ("importSessionAvailable", "importSessionEpoch", "importSessionPhase",
                                  "importSessionPoint", "pruningImportStable")}
    epoch = imp["importSessionEpoch"]
    need(imp["importSessionAvailable"] is True and imp["pruningImportStable"] is True
         and type(epoch) is int and 0 <= epoch < 2**64
         and imp["importSessionPhase"] == ("legacy-stable" if epoch == 0 else "idle"), "unstable import")
    parents = sorted(exact_hex(h, 128, "parent") for h in dag["virtualParentHashes"])
    need(parents and len(parents) == len(set(parents)), "missing or repeated parent")
    daa = dag["virtualDaaScore"]
    need(type(daa) is int and daa >= 0, "invalid virtual DAA")
    return dict(sink=exact_hex(dag["sink"], 128, "sink"), virtualDaa=daa, parents=parents, importState=imp)


def snapshot(node, control, expected, claim_ids):
    from testnet12_reopen_claims import snapshot as claims_snapshot

    rpc = node.rpc
    cut = boundary(rpc)
    tip = node.tip(control)
    need(tip == expected and tip["block"] == cut["sink"], "wrong restored tip")
    for key in ("palwCommitment", "utxoCommitment"):
        exact_hex(tip[key], 128, key)
    need(rpc.call("getServerInfo")["hasUtxoIndex"] is True, "supply requires UTXO index")
    inventory = kernel_rows(rpc, cut["virtualDaa"])
    supply = rpc.call("getCoinSupply", {})
    need(all(type(supply[k]) is int for k in ("circulatingSompi", "maxSompi"))
         and 0 <= supply["circulatingSompi"] <= supply["maxSompi"], "invalid indexed supply")
    now = max(cut["virtualDaa"], tip["daa"] + 1)
    accounting = economic_snapshot(rpc, tip, expected_next_daa=now)
    parent = dict(tip, parentStateRoot=tip["palwCommitment"])
    court = obligation_snapshot(control.read_committed_court_rows(rpc, parent))
    claims = claims_snapshot(rpc, tip, claim_ids)
    need(claims["virtualDaa"] == cut["virtualDaa"] and claims["nowDaa"] == now, "claim evaluation changed")
    need(node.tip(control) == tip and boundary(rpc) == cut, "changed observation cut")
    return dict(cut=cut, tip=tip, kernel=inventory, supply=supply, accounting=accounting,
                parentCourt=court, claims=claims)


def shutdown_trace(log):
    """Match private consensus manager joins. A pool exit hook is not a join."""
    events = []
    for line in log.splitlines():
        match = re.search(r"\bshutdown mono_ns=(\d+) thread=\S+ event=(\w+) (.*)", line)
        if match:
            stamp, event, detail = match.groups()
            fields = dict(re.findall(r"(\w+)=(\S+)", detail))
            events.append((int(stamp), event, fields))
    roles = {"header-processor", "body-processor", "virtual-processor", "pruning-processor"}
    assignments = [(t, f) for t, e, f in events if e == "worker_assigned"]
    need(len(assignments) == len(roles) and {f["role"] for _, f in assignments} == roles
         and len({f["worker"] for _, f in assignments}) == len(roles)
         and len({f["db"] for _, f in assignments}) == 1, "consensus workers not identified")
    db = assignments[0][1]["db"]
    requests = [t for t, e, f in events if e == "exit_requested" and f["db"] == db]
    need(len(requests) == 1, "ambiguous exit request")
    joined = {}
    for assigned, row in assignments:
        worker = row["worker"]
        pairs = [(t, e, f) for t, e, f in events if e in ("join_start", "join_end")
                 and f.get("owner") == "manager" and f.get("worker") == worker]
        need([e for _, e, _ in pairs] == ["join_start", "join_end"] and pairs[1][2]["ok"] == "true"
             and assigned <= pairs[0][0] <= pairs[1][0] and requests[0] <= pairs[1][0], "incomplete worker join")
        joined[row["role"]] = pairs[1][0]
    opened = Counter(f["db"] for _, e, f in events if e == "db_open")
    closed = [(t, f) for t, e, f in events if e == "db_inner_dropped"]
    need(opened[db] == 1 and all(n == 1 for n in opened.values())
         and Counter(f["db"] for _, f in closed) == opened and all(f["panicking"] == "false" for _, f in closed),
         "incomplete DB release")
    released, = [t for t, f in closed if f["db"] == db]
    need(released >= max(joined.values()), "DB released before joins")
    return dict(childExitRequestedNs=requests[0], childConsensusJoinNs=joined, childLastConsensusJoinNs=max(joined.values()),
                childDbReleasedNs=released, dbCount=len(opened),
                shutdownStartMessage="shutting down..." in log, completionMessage=None, allProcessWorkersExitedNs=None)


def parent_exit(record):
    keys = ("requestMonotonicNs", "signalReturnedMonotonicNs", "waitStartedMonotonicNs",
            "waitCompletedMonotonicNs", "pidGoneObservedMonotonicNs")
    times = [record[k] for k in keys]
    need(record["waitCompleted"] is True and record["exitedBeforeStop"] is False and record["shutdownFailed"] is False
         and type(record["exitCode"]) is int and record["exitCode"] == 0
         and all(record[k] is None for k in ("timeoutMonotonicNs", "terminateRequestedMonotonicNs", "killRequestedMonotonicNs"))
         and all(type(t) is int and t > 0 for t in times) and times == sorted(times), "unverified graceful stop")
    return dict(zip(keys, times, strict=True))


def summarize(directory, labels, expected, original_claims):
    """Compare three opens of one copy. Missing operational evidence stays explicit."""
    def read(label, suffix):
        with (directory / (label + suffix)).open() as stream:
            return json.load(stream)

    need(len(labels) == len(set(labels)) == 3, "two reopens required")
    canonical = None
    children = set()
    db = None
    stops = []
    for label in labels:
        start = read(label, "-start.json")
        ready = read(label, "-ready.json")
        end = read(label, "-exit.json")
        parent = read(label, "-parent.json")
        pid = start["pid"]
        need(type(pid) is int and pid > 0 and pid not in children and pid == ready["pid"] == end["pid"] == parent["child"]
             and parent["exit"] == 0 and ready["sink"] == expected["block"], "different child or sink")
        children.add(pid)
        need(db in (None, parent["datadirIdentity"]) and len(parent["datadirIdentity"]) == 2, "different DB directory")
        db = parent["datadirIdentity"]
        log = (directory / (label + ".log")).read_bytes()
        need(hashlib.sha256(log).hexdigest() == end["logSha256"], "changed child log")
        stop = parent_exit(end)
        need(parent["contextExitStartNs"] <= stop["requestMonotonicNs"] <= stop["pidGoneObservedMonotonicNs"]
             <= parent["contextExitCompleteNs"], "stop outside parent observation")
        if stops:
            need(stops[-1]["parent"]["pidGoneObservedMonotonicNs"] < stop["requestMonotonicNs"], "overlapping shutdown")
        stops.append(dict(label=label, pid=pid, parent=stop, child=shutdown_trace(log.decode(errors="replace"))))
        state = read(label, "-state.json")
        observed = read(label, ".claims.json")
        history = observed["claims"]
        need(state["tip"] == observed["tip"] == expected and state["cut"]["sink"] == expected["block"]
             and state["cut"]["importState"]["importSessionEpoch"] == parent["importEpoch"]
             and {row["claim"] for row in history["originals"]} == set(original_claims)
             and len(history["originals"]) == len(original_claims) > 0, "incomplete checkpoint")
        current = dict(state=state, history=history, samples=read(label, "-samples.json"), executions=read(label, "-exec.json"))
        encoded = json.dumps(current, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()
        need(canonical in (None, encoded), "restored state mismatch")
        canonical = encoded
    return dict(opens=len(labels), reopens=len(labels)-1, datadirIdentity=db, processes=stops,
                stateSha256=hashlib.sha256(canonical).hexdigest(), inventoryMatched=True,
                kernelRows=state["kernel"]["totalRows"], kernelRowsSha256=state["kernel"]["rowsSha256"],
                ledgerRoot=state["kernel"]["ledgerRoot"], auxRoot=state["kernel"]["auxRoot"],
                historicalClaims=len(history["originals"]), historicalFinals=len(history["finals"]),
                liveClaimReadsComplete=state["claims"]["complete"],
                safeFrontierDaa=state["accounting"]["settlement"]["safeFrontierDaa"],
                supply=state["supply"], importState=state["cut"]["importState"],
                allProcessWorkerTimingVerified=False, initialSyncVerified=False, liveQualification=False)
