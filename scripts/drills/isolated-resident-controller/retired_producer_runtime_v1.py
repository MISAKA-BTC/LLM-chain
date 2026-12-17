#!/usr/bin/env python3
"""Attest four reopened Gen5 nodes after disabling the retired source producer.

The held supplier, checkpoint, canonical runtime predecessor, approved startup
specification, and failed transaction-free reopen are fixed. This adapter only
inspects processes, native RPC and immutable artifacts. It cannot launch nodes.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, ExitStack
import fcntl
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess

EV = Path("/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210")
OLD = EV / "mac-candidate-reopen-5698-01"
KIND = "retired-source-producer-disabled"
START_SHA = "88ea8e65c9586d0ca80e14600b7f6bd9c1d707cb95c9e09f9ed5a0c502104699"
BEFORE_SHA = "9b306858296abbfab76edb9e48c6d2ec376841185761f8405db7cf31616adafa"
SPEC_SHA = "3b59d68197fa4b48d418fa961ef715c396ab88a5441bbff573ac33764a89cca9"
OLD_RUNTIME = dict(path=str(EV/"continuation-key-bind-operation-v10-01/current-context.json"),
                   sha256="e465cc7f125721368f251da5cdefd1262b0ea4695bcda3250023a0de199e31eb")


def need(condition, message):
    if not condition:
        raise ValueError(message)


def ref(path):
    p = Path(path).resolve(strict=True)
    with p.open("rb") as stream:
        return dict(path=str(p), sha256=hashlib.file_digest(stream, "sha256").hexdigest())


def read(path):
    return json.loads(Path(path).read_bytes())


def checked(item):
    path = Path(item["path"])
    need(path.is_absolute() and path.resolve(strict=True) == path and item == ref(path), "invalid reference: " + str(path))
    return path


def pin(path, sha):
    return checked(dict(path=str(path), sha256=sha))


base_path = pin(EV/"restart_same_claim_cohort_locks_v6.py", "522fa73e3ef744c0b398ba0700958f5847a850ffb2bdb674840a535a5f7cfc86")
spec = importlib.util.spec_from_file_location("reviewed_runtime_v6", base_path)
base = importlib.util.module_from_spec(spec)
spec.loader.exec_module(base)
F, REPO, LIVE, FLOOR = base.F, base.REPO, base.LIVE, base.FLOOR
protected, preserve, cohort_context = base.protected, base.preserve, base.cohort_context
runtime_env, paced_controller = base.runtime_env, base.paced_controller
V = F/"variable-clock"
OP_SCHEMA = "same-claim-retired-source-recovery-operation-v1"
CTX_SCHEMA = "same-claim-retired-source-runtime-context-v1"


def launch_evidence(folder, prior):
    need(folder.parent == EV, "recovery launch outside evidence root")
    launch_ref = ref(folder/"intent.json")
    intent = read(checked(launch_ref))
    started = read(folder/"started.json")
    need(started == read(folder/"exec.json") and started["intent"] == launch_ref and
         type(started["pid"]) is int and started["pid"] > 1, "unmatched launch pid/intent")
    need(intent["schema"] == "same-claim-retired-producer-observer-start-v1" and intent["sourceProducer"] is False and
         ref(checked(intent["helper"]))["sha256"] == START_SHA, "unrecognized retired producer startup helper")
    original = read(pin(OLD/"native-stack-spec.json", SPEC_SHA))
    need(intent["priorSpec"] == ref(OLD/"native-stack-spec.json") and original["candidate"] == prior["candidate"] and
         original["nodeBinary"] == prior["nodeBinary"] and original["requirements"] == prior["startupRequirements"] and
         original["argv"][-1] == "--source-producer" and intent["argv"] == original["argv"][:-1],
         "startup changed beyond removing retired source producer")
    checked(original["launcher"])
    before = read(pin(OLD/"before.json", BEFORE_SHA))
    need(intent["checkpoint"] == before["checkpoint"] and
         before["launch"] == prior["launch"], "original checkpoint or predecessor launch changed")
    pin(OLD/"failure.json", "a090e929a15970b1b1d86c8f45666ab7715254315127b1bf060d5fb806bf63f5")
    pin(OLD/"stopped.json", "4055c29501d223d890068ee73bd76bb8d3ec917694059a04fe4cc88bdd236392")
    receipt = checked(intent["retirementReceipt"])
    need(intent["retirementReceipt"]["sha256"] == "f8e4ded5e65cf7a4fbc45840347dbcbe3e35476ee1180847561b1c69d0c58966"
         and sum(r["bond"] == intent["retiredBond"] for r in read(receipt)["retired"]) == 1,
         "retired supplier absent from original retirement receipts")
    return intent, original, before, started["pid"]


def process_set(c):
    intent, startup, before, pid = launch_evidence(c["recoveryDirectory"], c["originalContext"])
    leader = c["driver"].process_record(pid)
    need(leader["argv"] == intent["argv"] and leader["environment"] == startup["environment"] and
         leader["cwd"] == startup["cwd"], "running recovery launcher differs from reviewed exec")
    ids = c["common"].fleet.listeners()
    need(len(ids) == len(set(ids)) == 4 and None not in ids, "four distinct native RPC listeners required")
    old_pids = {r["pid"] for r in before["processes"]["nodes"]}
    need(not old_pids.intersection(ids), "an original PID remains")
    top = read(checked(c["topology"]))
    binary = checked(c["nodeBinary"])
    rows = []
    for index, new_pid in enumerate(ids):
        node = top["node"][index]
        row = c["driver"].process_record(new_pid, binary)
        expected_args = [str(binary), *node["argv"]]
        need(row["ppid"] == pid and row["cwd"] == startup["cwd"] and row["argv"] == expected_args and
             not any(a.startswith(("--palw-produce", "--palw-fee-outpoint")) for a in node["argv"]),
             "process does not map the same binary, DB arguments and disabled source")
        env = dict(before["processes"]["nodes"][index]["environment"])
        env["MISAKA_ISOLATED_RESTART_CHECKPOINT"] = startup["environment"]["MISAKA_ISOLATED_RESTART_CHECKPOINT"]
        if index == 0:
            env.pop("MISAKA_PRIVATE_FLOOR_PARENT")
            env["MISAKA_MOE3_SOURCE_REQUEST"] = str(F / ("moe3-source-" + top["profile"][2] + ".json"))
        need(row["environment"] == env, "node environment drifted beyond the standard non-source branch")
        db = next(Path(a.split("=", 1)[1]) for a in node["argv"] if a.startswith("--appdir=")).resolve(strict=True)
        paths = subprocess.check_output(["/usr/sbin/lsof", "-nP", "-p", str(new_pid), "-Fn"], text=True, timeout=10)
        need(any(line.startswith("n" + str(db) + "/") and line.endswith("/LOCK") for line in paths.splitlines()),
             "node has no open database lock under its original appdir")
        row.update(node=index+1, port=38120+index, mappedExecutable=str(binary), binarySha256=c["nodeBinary"]["sha256"])
        rows.append(row)
    observed = dict(launcher=leader, nodes=rows)
    if c.get("verifiedProcesses"):
        c["m"].same_switched_processes(c["verifiedProcesses"], observed)
    return observed


def capture(c, *, require_synced=True):
    processes = process_set(c)
    prior = protected(c)
    old = c["originalContext"]["observed"]
    target = old["nodes"][0]["profile"]
    initial = read(checked(read(checked(c["initialOwnerRecovery"]))["after"]))["checkpoint"]["block"]
    intent = read(c["recoveryDirectory"]/"intent.json")
    audit = c["audit"]

    def one(n):
        with closing(audit.WsRpc(port=38119+n, timeout=90)) as peer:
            call = lambda method, *args: audit.request(peer, method, *args)
            dag = call("getBlockDagInfo")
            info, status = call("getInfo"), call("getPalwNodeStatus")
            need(info["isSynced"] is True and status["pruningImportStable"] and status["importSessionAvailable"] and
                 status["importSessionPhase"] in ("idle", "legacy-stable"), "native synchronization or import incomplete")
            need([status[k] for k in ("genesisHash","consensusParamsId","consensusScheduleId")] ==
                 [intent["checkpoint"][k] for k in ("genesis","params","schedule")], "network identity changed")
            peers = call("getConnectedPeerInfo")["peerInfo"]
            need(peers and all(p["address"]["ip"] == "127.0.0.1" and not p["is_ibd_peer"] for p in peers),
                 "external, missing, or IBD peer")
            for block in {initial, intent["checkpoint"]["block"]}:
                need(call("getBlock", {"hash":block,"includeTransactions":False})["block"]["verboseData"]["isChainBlock"],
                     "original selected checkpoint left chain")
            result = call("getPalwFenceSchedule", {"view":"isolated-gc2-profile-v1","key":""})
            need(result["available"] and result["found"] and json.loads(result["viewJson"]) == target, "native profile differs")
            bond = call("getPalwBondDetail", {"bond":intent["retiredBond"]})
            need(bond["available"] and bond["found"] and json.loads(bond["viewJson"])["status"] == "retiring",
                 "native supplier retirement unconfirmed")
            snapshot = c["common"].snapshot(peer, dag["sink"], [])
            pool = call("getMempoolEntries", {"includeOrphanPool":True,"filterTransactionPool":False})["mempoolEntries"]
            txs = sorted((c["switch"].tx_core(e["transaction"]) for e in pool), key=lambda t:t["id"])
            need(call("getBlockDagInfo") == dag, "selected state moved during native readback")
            return dict(node=n, peerId=info["p2pId"], isSynced=True, snapshot=snapshot, profile=target,
                        virtualDaa=dag["virtualDaaScore"], pendingTransactions=txs)

    with ThreadPoolExecutor(max_workers=4) as pool:
        rows = list(pool.map(one, range(1,5)))
    need(len({r["peerId"] for r in rows}) == 4, "duplicate peer identity")
    for key in ("snapshot", "profile", "virtualDaa", "pendingTransactions"):
        need(all(r[key] == rows[0][key] for r in rows), "four nodes disagree on " + key)
    need(process_set(c) == processes and protected(c) == prior, "processes or protected inputs changed")
    need(ref(V/"origin.json") == old["origin"], "clock origin changed")
    return dict(checkpoint=rows[0]["snapshot"]["checkpoint"], nodes=rows, processes=processes,
                launch=c["launch"], protected=prior, clock=read(V/"clock.json"), clockSha256=ref(V/"clock.json")["sha256"],
                origin=old["origin"], permitAbsent=True)


def prepare_context(folder):
    old = base.current_context(OLD_RUNTIME)
    intent, startup, before, pid = launch_evidence(folder, old)
    launch = dict(launcherPid=pid, sourceProducer=False, recoveryIntent=ref(folder/"intent.json"),
                  nativeStackSpec=intent["priorSpec"], disabledBond=intent["retiredBond"])
    return dict(old, originalContext=old, recoveryDirectory=folder, launch=launch, contextKind=KIND), before


def verify_pair(c, before, after):
    base.compare_state(before, after)
    need(not any(r["pendingTransactions"] for r in before["nodes"] + after["nodes"]),
         "pending operation at recovery boundary")
    base.preserve(before["protected"], after["protected"])
    need(after["launch"] == c["launch"], "recorded launch differs")


def current_context(item):
    row = read(checked(item))
    need(row["schema"] == CTX_SCHEMA and row["contextKind"] == KIND and row["predecessorContext"] == OLD_RUNTIME and
         row["authorizedReplacements"] == [] and row["authorizedAdditions"] == {}, "retired recovery context required")
    op = read(checked(row["transition"]))
    need(op["schema"] == OP_SCHEMA and op["operation"] == KIND and op["status"] == "PASS" and
         op["helper"] == ref(Path(__file__)) and row["observedAfter"] == op["after"] and
         op["before"] == ref(pin(OLD/"before.json", BEFORE_SHA)) and op["predecessorContext"] == OLD_RUNTIME,
         "actual immutable retired recovery operation required")
    folder = checked(op["intent"]).parent
    c, before = prepare_context(folder)
    need(op["intent"] == ref(folder/"intent.json"), "launch receipt path changed")
    after = read(checked(op["after"]))
    verify_pair(c, before, after)
    c.update(contextRef=item, observed=after, verifiedProcesses=after["processes"], protectedTrees=after["protected"])
    c["x"] = (*c["x"][:6], c["launch"], after)
    process_set(c)
    return c


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("recovery", type=Path)
    parser.add_argument("--out", required=True, type=Path, help="New direct child of the evidence root")
    args = parser.parse_args()
    out = args.out.absolute()
    need(out.parent == EV and not out.exists(), "new evidence directory required")
    with ExitStack() as stack:
        for path in (REPO/"target/.palw-native-validation.lock", LIVE/"r13-operations/fleet.lock"):
            lock = stack.enter_context(path.open("r"))
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        c, before = prepare_context(args.recovery.resolve(strict=True))
        after = capture(c)
        verify_pair(c, before, after)
        out.mkdir(mode=0o700)
        after_ref = base.save(out/"after.json", after)
        op = base.save(out/"operation.json", dict(schema=OP_SCHEMA, operation=KIND, status="PASS", helper=ref(Path(__file__)),
                     predecessorContext=OLD_RUNTIME, intent=ref(args.recovery/"intent.json"), before=ref(OLD/"before.json"), after=after_ref))
        ctx = base.save(out/"current-context.json", dict(schema=CTX_SCHEMA, contextKind=KIND, predecessorContext=OLD_RUNTIME,
                        transition=op, observedAfter=after_ref, authorizedReplacements=[], authorizedAdditions={}))
        print(json.dumps(dict(currentContext=ctx, operation=op)))


if __name__ == "__main__":
    main()
