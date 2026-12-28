"""Compare four testnet nodes' selected header and locally reconstructed parent state at a supplied block."""
import argparse
from contextlib import ExitStack, closing
from datetime import datetime, timezone
import json
import re

from misaka_wrpc_json import WsRpc
from protected_claim_observation import hash64, require, unsigned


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


class SelectionLost(ValueError):
    """A well-formed reply explicitly placed the requested block off chain."""


def selected(rpc, block, *, with_acceptance=False):
    body = rpc.call("getBlock", dict(hash=block, includeTransactions=False))["block"]
    header, verbose = body["header"], body["verboseData"]
    require(header["hash"] == verbose["hash"] == hash64(block) and type(verbose["isChainBlock"]) is bool,
            "invalid selected block response")
    row = dict(block=block, parent=hash64(verbose["selectedParentHash"]), daa=unsigned(header["daaScore"]),
               blue=unsigned(header["blueScore"]), palwCommitment=hash64(header["palwStateRoot"]),
               utxoCommitment=hash64(header["utxoCommitment"]))
    if not verbose["isChainBlock"]:
        raise SelectionLost("pinned block is not selected on this node")
    if with_acceptance:
        row["acceptedIdMerkleRoot"] = hash64(header["acceptedIdMerkleRoot"])
    return row


def read_checkpoint(rpc, block, *, include_parent_daa):
    hash64(block)
    node = identity(rpc)
    header = selected(rpc, block)
    page = rpc.call("getPalwStateCarriage", dict(blockHash=block, offset=0, limitBytes=1024))
    require(page["available"], f"node cannot reconstruct pinned state: {page.get('reason')}")
    require(page["header"]["hash"] == block and page["parentHeader"]["hash"] == header["parent"]
            and page["offset"] == 0 and page["totalBytes"] > 0, "state carriage names a different checkpoint")
    at = dict(header, genesis=node["genesis"], params=node["params"], schedule=node["schedule"],
              parentStateRoot=hash64(page["stateRoot"]))
    if include_parent_daa:
        at["parentDaa"] = unsigned(page["parentHeader"]["daaScore"])
        require(at["parentDaa"] <= header["daa"], "selected parent DAA exceeds checkpoint")
    return node, at


def confirm_checkpoint(rpc, node, common, *, include_selected_daa):
    block = common["block"]
    require(identity(rpc) == node, "peer or import generation changed")
    current = selected(rpc, block)
    require(current["parent"] == common["parent"], "pinned parent changed")
    if include_selected_daa:
        require(all(current[field] == common[field] for field in current), "selected header changed")
        node["selectedDaa"] = current["daa"]
    dag = rpc.call("getBlockDagInfo")
    node.update(sink=hash64(dag["sink"]), virtualDaa=dag["virtualDaaScore"])
    return node


def observe(peers, block, *, map_peers=map, include_selected_daa=False, include_parent_daa=False):
    hash64(block)
    require(len(peers) == 4, "exactly four nodes required")

    def first(rpc):
        return read_checkpoint(rpc, block, include_parent_daa=include_parent_daa)

    def confirm(rpc, node, common):
        return confirm_checkpoint(rpc, node, common, include_selected_daa=include_selected_daa)

    return observe_phases(peers, block, first, confirm, map_peers=map_peers)


def observe_phases(peers, block, first, confirm, *, map_peers=map):
    """Keep the same two barriers when each phase runs over authenticated host channels."""
    hash64(block)
    require(len(peers) == 4, "exactly four nodes required")
    return _observe_fleet(peers, block, first, confirm, map_peers, 4)


def observe_eight_local(peers, block):
    """Fresh local checkpoint only. Public fleet operations still require exactly four nodes."""
    hash64(block)
    require(len(peers) == 8, "exactly eight isolated nodes required")

    def first(peer):
        return read_checkpoint(peer, block, include_parent_daa=True)

    def confirm(peer, node, common):
        return confirm_checkpoint(peer, node, common, include_selected_daa=True)

    return _observe_fleet(peers, block, first, confirm, map, 8)


def _observe_fleet(peers, block, first, confirm, map_peers, count):
    nodes, checkpoints = zip(*map_peers(first, peers))
    common = checkpoints[0]
    require(common["block"] == block, "checkpoint block changed")
    require(len(nodes) == len({node["peer"] for node in nodes}) == count, "duplicate node identity")
    require(all(at == common for at in checkpoints), "pinned ledger or consensus identity differs")

    # A reorg or a pruning import while the remaining peers were read invalidates this observation.
    checked = list(map_peers(lambda rpc, node: confirm(rpc, node, common), peers, nodes))
    require(len(checked) == count, "missing confirmation")
    return dict(observedAt=datetime.now(timezone.utc).isoformat(), checkpoint=common, nodes=checked)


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
