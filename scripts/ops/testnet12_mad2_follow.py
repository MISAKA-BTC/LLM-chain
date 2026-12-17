"""Read four T12 nodes before or after standalone FirstEnrollmentV1.

The old-profile diagnostic remains pinned. For a successor, supply the independently
pinned override and native dnsseeder --check-profile receipt. This reader cannot
approve deployment, sign, or infer service eligibility from a successful read.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
from hashlib import sha256, sha3_512
import json
from pathlib import Path
import re
import struct

import testnet12_mad2_first_preflight as first
from testnet12_public_fence_observe import WsRpc, observe, selected, read_committed_court_rows
import testnet12_public_fence_preflight as gate
from testnet12_public_fence_preflight import require, uint

DOMAIN = b"MISAKA/testnet-12/MAD2/first-enrollment/v1"


def check_inputs(old_bytes, native_bytes, native_digest, successor=None, successor_digest=None):
    require(sha256(old_bytes).hexdigest() == gate.PROFILE_SHA256, "wrong_original_profile")
    require(sha256(native_bytes).hexdigest() == native_digest, "wrong_native_receipt")
    report = first.document(native_bytes)
    require(report["network"] == "testnet-12" and report["identity"] == first.PRIOR_IDENTITY
            and report["genesis"] == gate.IDENTITY["genesis"], "unexpected_chain")
    identity = {k: report[k] for k in gate.IDENTITY}
    if successor is None:
        require(successor_digest is None and identity == gate.IDENTITY, "unexpected_original_ids")
        return identity, None
    require(sha256(successor).hexdigest() == successor_digest, "wrong_successor_profile")
    for k in ("params", "schedule"):
        require(re.fullmatch("[0-9a-f]{64}", identity[k]) and int(identity[k], 16)
                and identity[k] != gate.IDENTITY[k], "missing_successor_ids")
    candidate = first.document(successor)
    stage = candidate[first.STAGE]
    # Only validate the standalone descriptor. Actual parent selection is
    # checked against the active chain, not inferred from the override.
    first.validate_overlay(first.document(old_bytes), candidate)
    return identity, stage


def encoded(stage):
    """Borsh FirstEnrollmentV1, including the four fields of CapacityAnchorV1."""
    a = stage["adoption_anchor"]
    return b"".join([struct.pack("<H", stage["version"]), bytes.fromhex(stage["network"]),
                     bytes.fromhex(stage["genesis"]), struct.pack("<Q", stage["activation_daa"]),
                     bytes.fromhex(a["block"]), struct.pack("<QQ", a["daa_score"], a["blue_score"]),
                     bytes.fromhex(a["palw_state"]), bytes.fromhex(stage["prior_params_id"]),
                     bytes.fromhex(stage["prior_schedule_id"]), bytes.fromhex(stage["prior_identity_id"]),
                     bytes.fromhex(stage["admission_plan"])])


def history(rows, stage, parent_daa):
    counts = gate.history_counts(rows)
    if stage is None:
        require(not counts["boundary"] and not counts["registration"], "unexpected_first_history")
        return dict(counts=counts, phase="original")
    start = stage["activation_daa"]
    if parent_daa < start:
        require(not any(counts.values()), "prior_committee_history")
        return dict(counts=counts, phase="before_boundary")
    raw = encoded(stage)
    require(rows.get(gate.MAD2_EXACT["boundary"]) == raw, "wrong_committed_boundary")
    stage_id = sha3_512(DOMAIN + raw).digest()
    result = dict(counts=counts, stageId=stage_id.hex(), phase="boundary_only")
    if not counts["registration"]:
        require(sum(counts.values()) == 1, "incomplete_registration_history")
        return result
    record = rows[gate.MAD2_EXACT["registration"]]
    require(len(record) == 136 and record[:64] == stage_id, "wrong_registration_stage")
    block, daa = record[64:128], int.from_bytes(record[128:], "little")
    generation = rows.get(gate.MAD2_PREFIX["generation"] + block, b"")
    opening = rows.get(gate.MAD2_PREFIX["opening"] + block, b"")
    end = start + first.SERVICE_DURATION
    authority = rows.get(gate.MAD2_EXACT["authority"], b"")
    require(len(authority) == 200 and all(any(authority[i:i+64]) for i in (0,64,128)),
            "malformed_committed_authority")
    require(any(block) and start <= daa < end and daa <= parent_daa
            and len(generation) == 144 and int.from_bytes(generation[-8:], "little") == end
            and len(opening) > 4 and int.from_bytes(opening[:4], "little") == len(opening)-4,
            "inconsistent_first_generation")
    result.update(phase="registered", registrationBlock=block.hex(), registrationDaa=daa, serviceEnd=end)
    return result


def crossing(peer, stage):
    a = stage["adoption_anchor"]
    parent = selected(peer, a["block"])
    require((parent["daa"], parent["blue"]) == (a["daa_score"], a["blue_score"]), "anchor_scores")
    page = peer.call("getVirtualChainFromBlock", dict(startHash=a["block"], includeAcceptedTransactionIds=False,
                                                     minConfirmationCount=None))
    require(not page["removedChainBlockHashes"] and page["addedChainBlockHashes"], "anchor_not_selected")
    child = selected(peer, page["addedChainBlockHashes"][0])
    start = stage["activation_daa"]
    require(child["parent"] == a["block"] and child["palwCommitment"] == a["palw_state"]
            and child["blue"] > parent["blue"] and start <= child["daa"] < start + first.SERVICE_DURATION,
            "wrong_first_crossing")
    before = read_committed_court_rows(peer, dict(child, parentStateRoot=child["palwCommitment"]))
    require(not any(gate.history_counts(before).values()), "anchor_already_used")
    return child


def model_status(peer, model, cp, virtual):
    reply = peer.call("getPalwFenceSchedule", dict(view="mad2-admission", key=model))
    require(reply["available"] is True and reply["found"] is True, "unavailable_model")
    row = first.document(reply["viewJson"].encode())
    gate.check_authority_receipt(row)
    now = max(virtual, min(cp["daa"] + 1, first.MAX))
    require(row["kind"] == "palwMad2Admission" and row["selectedBlock"] == cp["block"]
            and uint(row["selectedDaa"]) and row["selectedDaa"] == cp["daa"]
            and uint(row["nowDaa"]) and uint(reply["nowDaa"]) and row["nowDaa"] == now == reply["nowDaa"],
            "model_clock_changed")
    data = row["model"]
    flags = ("authorized", "miningAuthorized", "marketExists", "marketMigrationPending", "stopped", "burnPaused")
    require(data["model"] == model and all(type(data[k]) is bool for k in flags)
            and (data["effectiveAdmissionYes"] is None or type(data["effectiveAdmissionYes"]) is bool)
            and (data["marketMigrationWaitingClaim"] is None or gate.digest64(data["marketMigrationWaitingClaim"])),
            "invalid_model_status")
    alloc = data["selectedEpochAllocation"]
    epoch = data["selectedAllocationEpoch"]
    boundary = data["nextAllocationBoundaryDaa"]
    require((epoch is None or uint(epoch)) and (boundary is None or uint(boundary) and boundary > cp["daa"]),
            "invalid_allocation_clock")
    if alloc is not None:
        require(all(uint(alloc[k]) for k in ("epoch", "epochStartDaa", "availableSompi"))
                and (alloc["availableBlockUnits"] is None or uint(alloc["availableBlockUnits"]))
                and alloc["epoch"] == epoch and alloc["epochStartDaa"] <= cp["daa"], "wrong_allocation_epoch")
    return row["authority"], {k: data[k] for k in (*flags, "marketMigrationWaitingClaim", "effectiveAdmissionYes",
                                                  "selectedEpochAllocation", "selectedAllocationEpoch",
                                                  "nextAllocationBoundaryDaa")}


def collect(peers, identity, stage, models):
    gate.validate_model_ids(models)
    require(len(peers) == 4, "four_peers_required")
    block = peers[0].call("getBlockDagInfo")["sink"]

    def snapshot(pool):
        report = observe(peers, block, map_peers=pool.map, include_selected_daa=True, include_parent_daa=True)
        cp = report["checkpoint"]
        for item in [cp, *report["nodes"]]:
            require(all(item[k] == identity[k] for k in gate.IDENTITY), "wrong_live_profile")
        require(cp["palwCommitment"] == cp["parentStateRoot"] and cp["parentDaa"] <= cp["daa"],
                "wrong_live_parent")
        nodes = report["nodes"]
        require(all(n["sink"] == block and uint(n["importEpoch"]) and uint(n["selectedDaa"])
                    and n["selectedDaa"] == cp["daa"] and uint(n["virtualDaa"])
                    and n["virtualDaa"] >= cp["daa"] for n in nodes)
                and len({n["virtualDaa"] for n in nodes}) == 1, "tip_changed")
        return report

    def read(peer):
        parent = selected(peer, cp["parent"])
        require(parent["daa"] == cp["parentDaa"], "parent_daa_changed")
        view = history(read_committed_court_rows(peer, cp), stage, parent["daa"])
        edge = crossing(peer, stage) if stage and cp["daa"] >= stage["activation_daa"] else None
        if edge and parent["daa"] < stage["activation_daa"]:
            require(edge["block"] == block, "unexpected_crossing_tip")
        if view["phase"] == "registered":
            receipt = selected(peer, view["registrationBlock"])
            require(receipt["daa"] == view["registrationDaa"] and receipt["blue"] <= parent["blue"],
                    "wrong_registration_block")
        readings = [model_status(peer, key, cp, virtual) for key in models]
        authority = readings[0][0]
        require(all(same == authority for same, _ in readings), "model_authorities_differ")
        # A later rotation may change the authority block, but cannot erase the receipt.
        require(not view["counts"]["authority"] or authority is not None, "lost_authority")
        return dict(parent=parent, history=view, crossing=edge, currentAuthority=authority,
                    models=dict(zip(models, (v for _, v in readings), strict=True)))

    with ThreadPoolExecutor(4) as pool:
        before = snapshot(pool)
        cp, virtual = before["checkpoint"], before["nodes"][0]["virtualDaa"]
        results = list(pool.map(read, peers))
        after = snapshot(pool)
    require(before["nodes"] == after["nodes"] and before["checkpoint"] == after["checkpoint"], "import_or_tip_changed")
    require(len({json.dumps(v, sort_keys=True, allow_nan=False) for v in results}) == 1, "peer_views_differ")
    return dict(diagnosticOnly=True, activationAllowed=False, signingAuthorized=False,
                nativeInvocationProven=False, before=before, after=after,
                matchingPeers=4, miningAuthorized=sum(v["miningAuthorized"] for v in results[0]["models"].values()),
                **results[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--original", required=True, type=Path)
    parser.add_argument("--native", type=Path, required=True)
    parser.add_argument("--native-sha256", required=True)
    parser.add_argument("--successor", type=Path)
    parser.add_argument("--successor-sha256")
    parser.add_argument("--model-id", action="append", required=True)
    parser.add_argument("--ports", type=int, nargs=4, required=True)
    args = parser.parse_args()
    require(len(set(args.ports)) == 4 and all(0 < port < 65536 for port in args.ports), "invalid_ports")
    identity, stage = check_inputs(args.original.read_bytes(), args.native.read_bytes(), args.native_sha256,
                                   args.successor.read_bytes() if args.successor else None, args.successor_sha256)
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p, timeout=120))) for p in args.ports]
        report = collect(peers, identity, stage, args.model_id)
    print(json.dumps(dict(report, nativeSha256=args.native_sha256, successorSha256=args.successor_sha256),
                     sort_keys=True, allow_nan=False))


if __name__ == "__main__":
    main()
