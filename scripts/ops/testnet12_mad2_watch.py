"""Watch the local T12 committee view. No custody access, vote or transaction RPC."""
import argparse
from contextlib import closing
from hashlib import sha256
import json
import time

from misaka_wrpc_json import WsRpc
from testnet12_public_fence_preflight import (IDENTITY, check_authority_receipt, digest64,
                                               require, uint, unique_object)

PORTS = (26314, 26344, 26354, 35354)


def point(rpc):
    info = rpc.call("getInfo")
    dag = rpc.call("getBlockDagInfo")
    status = rpc.call("getPalwNodeStatus")
    require(info["isSynced"] is True and info["p2pId"] and dag["network"] == "testnet-12"
            and digest64(dag["sink"]) and uint(dag["virtualDaaScore"])
            and status["genesisHash"] == IDENTITY["genesis"] and status["importSessionAvailable"] is True
            and status["pruningImportStable"] is True and status["importSessionPhase"] in ("legacy-stable", "idle"),
            "unstable node")
    return (dag["sink"], dag["virtualDaaScore"], status["consensusParamsId"], status["consensusScheduleId"],
            status["importSessionEpoch"], sha256(info["p2pId"].encode()).hexdigest())


def snapshot(rpc, config):
    before = point(rpc)
    block, virtual, params, schedule, epoch, peer = before
    require((params, schedule, peer) == (config["params"], config["schedule"], config["peer"]),
            "unexpected local peer or consensus settings")
    ids = config["models"]
    require(len(ids) == len(set(ids)) == 7 and all(digest64(k) for k in ids), "invalid model list")
    head = rpc.call("getBlock", dict(hash=block, includeTransactions=False))["block"]
    daa = head["header"]["daaScore"]
    require(head["header"]["hash"] == block and head["verboseData"]["isChainBlock"] is True
            and uint(daa), "not the selected header")
    now = max(virtual, min(daa+1, 2**64-1))
    models = {}
    for key in ["", *ids]:
        result = rpc.call("getPalwFenceSchedule", dict(view="mad2-admission", key=key))
        require(result["available"] is True and result["found"] is True, "missing MAD2 view")
        row = json.loads(result["viewJson"], object_pairs_hook=unique_object)
        check_authority_receipt(row)
        require(row["kind"] == "palwMad2Admission" and row["selectedBlock"] == block
                and uint(row["selectedDaa"]) and row["selectedDaa"] == daa
                and uint(row["nowDaa"]) and uint(result["nowDaa"])
                and row["nowDaa"] == result["nowDaa"] == now, "stale MAD2 view")
        if not key:
            authority = row["authority"]
            if authority is not None:
                require(all(authority[k] == config[k] for k in ("rosterMarker", "policy", "version")),
                        "committee changed")
            continue
        m = row["model"]
        require(row["authority"] == authority and m["model"] == key and type(m["miningAuthorized"]) is bool,
                "mixed committee or wrong model")
        proposal = m["latestProposal"]
        voting = None
        if proposal is not None and proposal["state"] == "VOTING":
            require(authority is not None and digest64(proposal["anchor"]) and uint(proposal["generation"])
                    and uint(proposal["deadlineExclusive"]) and now < proposal["deadlineExclusive"],
                    "unavailable or expired vote")
            voting = {k: proposal[k] for k in ("anchor", "generation", "deadlineExclusive")}
        models[key] = dict(miningAuthorized=m["miningAuthorized"], voting=voting)
    require(point(rpc) == before, "tip or import changed during observation")
    return dict(slot=config["slot"], block=block, daa=daa, virtual=virtual, epoch=epoch, peer=peer,
                authority=authority, models=models)


def watch(config):
    slot = config["slot"]
    require(type(slot) is int and 0 <= slot < 4, "unknown seat")
    previous = None
    while True:
        try:
            with closing(WsRpc(port=PORTS[slot], timeout=12)) as rpc:
                report = snapshot(rpc, config)
        except Exception as exc:
            report = dict(slot=slot, unavailable=type(exc).__name__)
        if report != previous:
            print(json.dumps(report, sort_keys=True, separators=(",", ":")), flush=True)
            previous = report
        time.sleep(30)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("config")
    watch(json.loads(parser.parse_args().config, object_pairs_hook=unique_object))
