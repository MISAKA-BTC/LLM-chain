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


class WatchError(ValueError):
    """Only constants supplied by this reader may enter the public journal."""


def check(ok, code):
    if not ok:
        raise WatchError(code)


def point(rpc):
    info = rpc.call("getInfo")
    dag = rpc.call("getBlockDagInfo")
    status = rpc.call("getPalwNodeStatus")
    check(info["isSynced"] is True and info["p2pId"] and dag["network"] == "testnet-12"
          and digest64(dag["sink"]) and uint(dag["virtualDaaScore"])
          and status["genesisHash"] == IDENTITY["genesis"] and status["importSessionAvailable"] is True
          and status["pruningImportStable"] is True and status["importSessionPhase"] in ("legacy-stable", "idle")
          and uint(status["importSessionEpoch"]), "unstable_node")
    parents = dag.get("virtualParentHashes")
    check(isinstance(parents, list) and all(digest64(v) for v in parents)
          and dag["sink"] in parents and len(set(parents)) == len(parents), "invalid_virtual_parents")
    return (dag["sink"], dag["virtualDaaScore"], status["consensusParamsId"], status["consensusScheduleId"],
            status["importSessionEpoch"], sha256(info["p2pId"].encode()).hexdigest(), tuple(sorted(parents)))


def snapshot(rpc, config):
    before = point(rpc)
    block, virtual, params, schedule, epoch, peer, parents = before
    check(peer == config["peer"], "peer_changed")
    check((params, schedule) == (config["params"], config["schedule"]), "profile_changed")
    if (params, schedule) != (IDENTITY["params"], IDENTITY["schedule"]):
        check("activationDaa" in config and "importEpoch" in config, "missing_successor_pins")
    if "importEpoch" in config:
        check(uint(config["importEpoch"]) and config["importEpoch"] == epoch, "import_changed")
    ids = config["models"]
    require(len(ids) == len(set(ids)) == 7 and all(digest64(k) for k in ids), "invalid model list")
    head = rpc.call("getBlock", dict(hash=block, includeTransactions=False))["block"]
    daa = head["header"]["daaScore"]
    check(head["header"]["hash"] == block and head["verboseData"]["isChainBlock"] is True
            and uint(daa) and daa <= virtual, "selection_lost")
    if "activationDaa" in config:
        check(uint(config["activationDaa"]) and daa >= config["activationDaa"], "before_activation")
    now = max(virtual, min(daa+1, 2**64-1))
    models = {}
    for key in ["", *ids]:
        result = rpc.call("getPalwFenceSchedule", dict(view="mad2-admission", key=key))
        check(result["available"] is True and result["found"] is True, "missing_view")
        row = json.loads(result["viewJson"], object_pairs_hook=unique_object)
        try:
            check_authority_receipt(row)
        except (ValueError, KeyError, TypeError) as exc:
            raise WatchError("invalid_authority_receipt") from exc
        check(row["kind"] == "palwMad2Admission", "wrong_view")
        check(row["selectedBlock"] == block
              and uint(row["selectedDaa"]) and row["selectedDaa"] == daa, "view_tip_changed")
        check(uint(row["nowDaa"]) and uint(result["nowDaa"])
              and row["nowDaa"] == result["nowDaa"] == now, "view_clock_changed")
        if not key:
            authority = row["authority"]
            if authority is not None:
                check(all(authority[k] == config[k] for k in ("rosterMarker", "policy", "version")),
                        "committee_changed")
            continue
        m = row["model"]
        check(row["authority"] == authority and m["model"] == key and type(m["miningAuthorized"]) is bool,
                "mixed_authority_or_model")
        proposal = m["latestProposal"]
        voting = None
        if proposal is not None and proposal["state"] == "VOTING":
            check(authority is not None and digest64(proposal["anchor"]) and uint(proposal["generation"])
                    and uint(proposal["deadlineExclusive"]) and now < proposal["deadlineExclusive"],
                    "unavailable_or_expired_vote")
            voting = {k: proposal[k] for k in ("anchor", "generation", "deadlineExclusive")}
        raw = json.dumps(m, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()
        models[key] = dict(miningAuthorized=m["miningAuthorized"], voting=voting,
                           modelViewSha256=sha256(raw).hexdigest())
    end = point(rpc)
    check(end[5] == peer, "peer_changed")
    check(end[4] == epoch, "import_changed")
    check(end[2:4] == (params, schedule), "profile_changed")
    check(end[0] == block, "selected_tip_moved")
    check(end[1] == virtual, "virtual_daa_moved")
    check(end[6] == parents, "virtual_parents_moved")
    return dict(slot=config["slot"], params=params, schedule=schedule, block=block, daa=daa, virtual=virtual, epoch=epoch, peer=peer,
                authority=authority, models=models)


def poll(config):
    slot = config["slot"]
    require(type(slot) is int and 0 <= slot < 4, "unknown seat")
    try:
        with closing(WsRpc(port=PORTS[slot], timeout=12)) as rpc:
            return snapshot(rpc, config)
    except WatchError as exc:
        return dict(slot=slot, unavailable=type(exc).__name__, reason=str(exc))
    except Exception as exc:
        # RPC messages and raw bodies must not be copied into system logs.
        return dict(slot=slot, unavailable=type(exc).__name__)


def watch(config, *, once=False):
    previous = None
    while True:
        report = poll(config)
        if report != previous:
            print(json.dumps(report, sort_keys=True, separators=(",", ":")), flush=True)
            previous = report
        if once:
            return int("unavailable" in report)
        time.sleep(30)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("config")
    parser.add_argument("--once", action="store_true")
    args = parser.parse_args()
    raise SystemExit(watch(json.loads(args.config, object_pairs_hook=unique_object), once=args.once))
