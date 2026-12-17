"""Read the public T12 PQ parent and adoption receipt on four selected chains.

This compares headers and committed table 212 with independent pins. It cannot
validate executed state, authorize a cut, or supply a missing asset inventory.
"""
import argparse
from contextlib import ExitStack, closing
from hashlib import sha256, sha3_512
from pathlib import Path
import json
import struct

from testnet12_mad2_follow import (WsRpc, collect_four, first, gate, read_committed_court_rows,
                                  pending_anchor, require, selected)

ADOPTION = b"PQ/testnet-12/adoption/v1"
NETWORK = first.network_domain(gate.IDENTITY["genesis"])
# PqFenceV1, including the required Some(MarketCloseV1) and four 32-byte IDs.
WIRE = struct.Struct("<H64s64sQ64sQQ64s64s64s64sQ" + "64s"*5 + "B64sQQQQ" + "64s"*3 + "32s"*4 + "64s64sQQ")
RECEIPT = struct.Struct("<64s64sQ64s64s64s")


def descriptor(raw, expected_id):
    require(len(raw) == WIRE.size and sha3_512(b"MISAKA/testnet-12/pq-fence/v1" + raw).hexdigest() == expected_id,
            "wrong_descriptor_id_or_width")
    (version, network, genesis, at, block, daa, blue, state, utxo, evm, policy, generation,
     owners, keys, moved, frozen, obligations, present, history, orders, refunds, sales, unsettled,
     code, seats, plan, prior, schedule, target, following, new_policy, suites, next_gen, recovery_gen) = WIRE.unpack(raw)
    require(version == 1 and network.hex() == NETWORK and genesis.hex() == gate.IDENTITY["genesis"],
            "wrong_descriptor_network")
    require(daa < at < first.MAX and blue < first.MAX and generation + 1 == next_gen < first.MAX
            and recovery_gen < first.MAX and new_policy != policy and prior != target and schedule != following,
            "invalid_descriptor_transition")
    require(present == 1 and not (orders or refunds or sales or unsettled), "missing_or_open_market")
    require(all(any(x) for x in (block, state, utxo, evm, policy, owners, keys, moved, frozen, obligations,
                                 history, code, seats, plan, prior, schedule, target, following, new_policy, suites)),
            "missing_descriptor_value")
    return dict(id=expected_id, at=at, block=block.hex(), daa=daa, blue=blue, state=state.hex(),
                utxo=utxo.hex(), evm=evm.hex(), priorParams=prior.hex(), priorSchedule=schedule.hex(),
                params=target.hex(), schedule=following.hex())


def profile(raw, digest, cut, prior_raw=None, prior_digest=None):
    require(sha256(raw).hexdigest() == digest, "wrong_native_receipt")
    report = first.document(raw)
    expected = dict(gate.IDENTITY)
    if cut:
        expected.update(params=cut["params"], schedule=cut["schedule"])
    require(report["network"] == "testnet-12" and report["identity"] == first.PRIOR_IDENTITY
            and all(report[k] == v for k, v in expected.items()), "wrong_live_profile")
    if cut:
        require(prior_raw is not None and sha256(prior_raw).hexdigest() == prior_digest, "wrong_prior_native_receipt")
        prior = first.document(prior_raw)
        require(prior["network"] == report["network"] and prior["genesis"] == report["genesis"]
                and prior["identity"] == report["identity"] and prior["params"] == cut["priorParams"]
                and prior["schedule"] == cut["priorSchedule"], "wrong_prior_profile")
    else:
        require(prior_raw is None and prior_digest is None, "unexpected_prior_receipt")
    return expected


def evm_header(peer, row):
    body = peer.call("getBlock", dict(hash=row["block"], includeTransactions=False))["block"]
    h, v = body["header"], body["verboseData"]
    require(gate.uint(h["version"]) and h["version"] >= 2
            and v["isChainBlock"] is True and row["block"] == h["hash"] == v["hash"]
            and row["utxoCommitment"] == h["utxoCommitment"]
            and gate.digest64(h["evmCommitmentRoot"]), "wrong_selected_evm_header")
    return h["evmCommitmentRoot"]


def read_edge(peer, cut):
    before = selected(peer, cut["block"])
    require((before["daa"], before["blue"], before["utxoCommitment"], evm_header(peer, before)) ==
            (cut["daa"], cut["blue"], cut["utxo"], cut["evm"]), "wrong_pq_anchor")
    page = peer.call("getVirtualChainFromBlock", dict(startHash=cut["block"], includeAcceptedTransactionIds=False,
                                                     minConfirmationCount=None))
    require(page["removedChainBlockHashes"] == [] and page["addedChainBlockHashes"], "detached_pq_anchor")
    child = selected(peer, page["addedChainBlockHashes"][0])
    require(child["parent"] == cut["block"] and child["palwCommitment"] == cut["state"]
            and child["blue"] > cut["blue"] and cut["at"] <= child["daa"] < first.MAX,
            "wrong_pq_crossing")
    old = read_committed_court_rows(peer, dict(child, parentStateRoot=cut["state"]))
    require(ADOPTION not in old, "premature_pq_adoption")
    return child


def inspect(peer, cp, parent, rows, cut):
    raw = rows.get(ADOPTION)
    result = dict(parentEvmHeader=evm_header(peer, parent), selectedEvmHeader=evm_header(peer, cp),
                  parentMad2=gate.history_counts(rows), receiptMatched=False, crossing=None,
                  inventoryVerified=False, executionVerified=False)
    require(parent["blue"] < cp["blue"] and cp["daa"] < first.MAX, "invalid_header_order")
    if not cut or cp["daa"] < cut["at"]:
        require(raw is None, "unexpected_pq_receipt")
        if cut and pending_anchor(cp, cut["block"], cut["daa"], cut["blue"]):
            require(cp["utxoCommitment"] == cut["utxo"] and result["selectedEvmHeader"] == cut["evm"],
                    "wrong_pq_anchor")
            return dict(result, phase="awaiting_child_of_anchor")
        return dict(result, phase="pre_cut" if cut else "original")
    child = read_edge(peer, cut)
    result["crossing"] = child
    # A header authenticates its parent. The first crossing header cannot
    # authenticate the receipt inserted by its own state transition.
    if parent["daa"] < cut["at"]:
        require(raw is None and cp["block"] == child["block"], "wrong_pq_tip")
        return dict(result, phase="awaiting_child_of_crossing")
    require(child["daa"] <= parent["daa"] and child["blue"] <= parent["blue"]
            and (child["blue"] != parent["blue"] or child["block"] == parent["block"]), "wrong_receipt_ancestry")
    expected = RECEIPT.pack(bytes.fromhex(NETWORK), bytes.fromhex(cut["id"]), cut["at"],
                            bytes.fromhex(cut["block"]), bytes.fromhex(cut["state"]), bytes.fromhex(child["block"]))
    require(raw == expected, "missing_or_wrong_pq_receipt")
    return dict(result, phase="committed_receipt", receiptMatched=True)


def collect(peers, identity, models, cut=None):
    return collect_four(peers, identity, models, lambda *args: inspect(*args, cut))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", type=Path, required=True)
    parser.add_argument("--native-sha256", required=True)
    parser.add_argument("--prior-native", type=Path)
    parser.add_argument("--prior-native-sha256")
    parser.add_argument("--descriptor", type=Path)
    parser.add_argument("--fence-id")
    parser.add_argument("--model-id", action="append", required=True)
    parser.add_argument("--ports", type=int, nargs=4, required=True)
    args = parser.parse_args()
    require(len(set(args.ports)) == 4 and all(0 < port < 65536 for port in args.ports), "invalid_ports")
    require((args.descriptor is None) == (args.fence_id is None), "descriptor_pair_required")
    cut = None
    if args.descriptor:
        with args.descriptor.open("rb") as f:
            cut = descriptor(f.read(WIRE.size + 1), args.fence_id)
    identity = profile(args.native.read_bytes(), args.native_sha256, cut,
                       args.prior_native.read_bytes() if args.prior_native else None, args.prior_native_sha256)
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p, timeout=120))) for p in args.ports]
        result = collect(peers, identity, args.model_id, cut)
    print(json.dumps(dict(result, nativeSha256=args.native_sha256, priorNativeSha256=args.prior_native_sha256,
                          descriptorId=args.fence_id),
                     sort_keys=True, allow_nan=False))


if __name__ == "__main__":
    main()
