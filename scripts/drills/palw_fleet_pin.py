"""Compare four testnet nodes' selected header and locally reconstructed parent state at a supplied block."""
import argparse
from contextlib import ExitStack, closing
from datetime import datetime, timezone
import json
import re

from misaka_wrpc_json import WsRpc
from protected_claim_observation import hash64, require


def identity(rpc):
    info = rpc.call("getInfo")
    status = rpc.call("getPalwNodeStatus")
    require(info["isSynced"] is True and info["p2pId"], "node is not synced or has no peer identity")
    require(status["importSessionAvailable"] and status["pruningImportStable"]
            and status["importSessionPhase"] in ("legacy-stable", "idle"), "pruning import is incomplete")
    params, schedule = status["consensusParamsId"], status["consensusScheduleId"]
    require(all(re.fullmatch("[0-9a-f]{64}", pin) and int(pin, 16) for pin in (params, schedule)),
            "invalid consensus fingerprint")
    return dict(peer=info["p2pId"], genesis=hash64(status["genesisHash"]), params=params,
                schedule=schedule, importEpoch=status["importSessionEpoch"])


def selected(rpc, block):
    body = rpc.call("getBlock", dict(hash=block, includeTransactions=False))["block"]
    header, verbose = body["header"], body["verboseData"]
    require(header["hash"] == verbose["hash"] == block and verbose["isChainBlock"] is True,
            "pinned block is not selected on this node")
    return dict(block=block, parent=hash64(verbose["selectedParentHash"]), daa=header["daaScore"], blue=header["blueScore"],
                palwCommitment=hash64(header["palwStateRoot"]), utxoCommitment=hash64(header["utxoCommitment"]))


def observe(peers, block):
    hash64(block)
    require(len(peers) == 4, "exactly four nodes required")
    nodes, common = [], None
    for rpc in peers:
        node = identity(rpc)
        require(all(prior["peer"] != node["peer"] for prior in nodes), "duplicate node identity")
        header = selected(rpc, block)
        page = rpc.call("getPalwStateCarriage", dict(blockHash=block, offset=0, limitBytes=1024))
        require(page["available"], f"node cannot reconstruct pinned state: {page.get('reason')}")
        require(page["header"]["hash"] == block and page["parentHeader"]["hash"] == header["parent"]
                and page["offset"] == 0 and page["totalBytes"] > 0, "state carriage names a different checkpoint")
        at = dict(header, genesis=node["genesis"], params=node["params"], schedule=node["schedule"],
                  parentStateRoot=hash64(page["stateRoot"]))
        require(common is None or at == common, "pinned ledger or consensus identity differs")
        common = at
        nodes.append(node)
    # A reorg or a pruning import while the remaining peers were read invalidates this observation.
    for rpc, node in zip(peers, nodes):
        require(identity(rpc) == node, "peer or import generation changed")
        require(selected(rpc, block)["parent"] == common["parent"], "pinned parent changed")
        dag = rpc.call("getBlockDagInfo")
        node.update(sink=hash64(dag["sink"]), virtualDaa=dag["virtualDaaScore"])
    return dict(observedAt=datetime.now(timezone.utc).isoformat(), checkpoint=common, nodes=nodes)


RECOVERY_LEAD_DAA = 512


def recovery_boundary(report):
    from tb1_recovery_request import GENESIS
    checkpoint = report["checkpoint"]
    require(checkpoint["genesis"] == GENESIS and
            checkpoint["params"] == "4d2b4faf3ba1bfd740e374c7d6f9620bbd6a672ed87baad4700acb6d6fe14d9e",
            "expected deployed pre-recovery testnet-12 profile")
    nodes = report["nodes"]
    require(len({node["peer"] for node in nodes if node["peer"]}) == 4 and all(
        node[field] == checkpoint[field] for node in nodes for field in ("genesis", "params", "schedule")),
        "expected four distinct peers on the checkpoint profile")
    scores = [node["virtualDaa"] for node in nodes]
    require(len(scores) == 4 and all(type(score) is int and 0 <= checkpoint["daa"] <= score for score in scores),
            "expected four virtual DAA scores covering the checkpoint")
    highest = max(scores)
    cut = highest + RECOVERY_LEAD_DAA
    require(cut < 2**64 - 1, "activation exceeds the usable DAA range")
    return dict(maxVirtualDaa=highest, leadDaa=RECOVERY_LEAD_DAA, currentProtocolActivationDaa=cut, commonRolesActivationDaa=cut, initialRecoveryActivationDaa=cut)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--block", required=True, type=hash64)
    parser.add_argument("--ports", type=int, nargs=4, required=True, help="four local wRPC ports, one tunnel per node")
    parser.add_argument("--initial-recovery-boundary", action="store_true",
                        help="calculate both activation cuts from this live pre-build fleet observation")
    parser.add_argument("--role-release-v2", type=hash64, metavar="ASSIGNMENT", help="verify four original ROLE lots in the committed parent state")
    parser.add_argument("--role-profile", help="fixed --print-paid-devnet-genesis V2 output")
    parser.add_argument("--role-seats", help="expected state of slots 0..3, H=held and R=released")
    parser.add_argument("--role-state-root", type=hash64, help="expected parent root from a prior observation at the same carrier")
    args = parser.parse_args()
    if args.role_release_v2:
        if not args.role_profile or not re.fullmatch("[HR]{4}", args.role_seats or ""):
            parser.error("--role-release-v2 requires --role-profile and four --role-seats H/R values")
    elif args.role_profile or args.role_seats or args.role_state_root:
        parser.error("ROLE observation inputs require --role-release-v2")
    with ExitStack() as stack:
        clients = [stack.enter_context(closing(WsRpc(port=port, timeout=90))) for port in args.ports]
        report = observe(clients, args.block)
        if args.role_release_v2:
            from tb1_role_release_observation import four_observations
            with open(args.role_profile) as source:
                profile = json.load(source)
            report["roleReleaseV2"] = four_observations(clients, report, args.role_release_v2, profile,
                                                       args.role_seats, args.role_state_root)
        if args.initial_recovery_boundary:
            report["initialRecoveryBoundary"] = recovery_boundary(report)
        print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
