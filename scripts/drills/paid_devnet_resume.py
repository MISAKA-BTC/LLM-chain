"""Verify an existing four-node paid Devnet checkpoint before resuming work.

Run with the paid manifest and the original data directories. The JSON output
reports which paid-claim prerequisites the selected chain actually contains.
"""

import argparse
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path
import struct

from misaka_wrpc_json import WsRpc
from palw_fleet_pin import observe
from protected_claim_observation import require


def read_view(peer, view, key=""):
    reply = peer.call("getPalwFenceSchedule", {"view": view, "key": key})
    require(reply["available"] and reply["found"], f"checkpoint has no {view} view")
    return json.loads(reply["viewJson"])


def wire_bytes(value):
    return bytes.fromhex(value) if isinstance(value, str) else bytes(value)


def read_committed_court_rows(peer, checkpoint):
    block = checkpoint["block"]
    proof = peer.call("getPalwStateProof", {"blockHash": block, "collection": "kernel-aux-v32"})
    require(proof["available"] and proof["blockHash"] == block and proof["collection"] == "kernel-aux-v32", "checkpoint has no authenticated kernel aux proof")
    preimage = wire_bytes(proof["statePreimage"])
    root = hashlib.blake2b(preimage, key=b"misaka-palw/state-v2/state-root/v1").hexdigest()
    require(root == proof["header"]["palwStateRoot"] == checkpoint["parentStateRoot"], "kernel aux proof has the wrong parent root")
    kernel_tag = b"kernel-route/v1"
    require(preimage.count(kernel_tag) == 1, "checkpoint has no unique kernel route commitment")
    commitment = preimage.index(kernel_tag) + len(kernel_tag)
    aux = hashlib.blake2b(key=b"misaka-palw/kernel-route/aux-root/v1")
    aux.update(struct.pack("<Q", len(proof["rows"])))
    court_rows = {}
    previous = None
    for row in proof["rows"]:
        key, value = wire_bytes(row["key"]), wire_bytes(row["value"])
        require(len(key) >= 5 and int.from_bytes(key[1:5], "little") == len(key) - 5, "invalid native aux key")
        ordinal = (key[0], key[5:])
        require(previous is None or previous < ordinal, "native aux keys are not in consensus order")
        previous = ordinal
        aux.update(key)
        aux.update(struct.pack("<I", len(value)))
        aux.update(value)
        if key[0] == 212:
            court_rows[key[5:]] = value
    require(preimage[commitment + 64:commitment + 128] == aux.digest(), "native aux rows do not match the parent commitment")
    return court_rows


def read_award_clock(peer, checkpoint, claim, work):
    block = checkpoint["block"]
    award = read_view(peer, "moe3-award", claim)
    require(award["selectedBlock"] == block, "checkpoint moved during award read")
    vesting = peer.call("getPalwVesting", {"bond": "", "payoutAddress": "", "claimId": claim, "limit": 1, "after": ""})
    require(vesting["available"] and vesting["tipDaa"] == checkpoint["daa"], "award clock is unavailable at the checkpoint")
    court_rows = read_committed_court_rows(peer, checkpoint)
    receipt = court_rows.get(b"W" + bytes.fromhex(work), b"")
    require(len(receipt) == 72, "checkpoint parent has no FOW1 receipt for this work")
    subject, baseline = struct.unpack("<64sQ", receipt)
    public_final = court_rows.get(b"FOW1G14F" + subject, b"")
    require(public_final[:64] == bytes.fromhex(claim), "FOW1 work receipt does not match this G14 Final claim")
    settled = vesting["settledAnchors"]
    require(settled >= baseline, "selected settled-anchor count precedes this Final receipt")
    return dict(
        claim=claim,
        work=work,
        finalSubject=subject.hex(),
        settledAtFinal=baseline,
        settledNow=settled,
        anchorsSinceFinal=settled - baseline,
        configuredDepth=vesting["secondClockDepth"],
        effectiveDepth=vesting["secondClockEscapedDepth"],
        nextDaa=vesting["nextDaa"],
        clockHalted=vesting["halted"],
        awardReceipt=award["receipt"],
    )


def inspect_checkpoint(directory, block, model, bond, fee_address, award_claim=None, award_work=None):
    local = json.loads((directory / "local-nodes.json").read_bytes())
    manifest = json.loads((directory / "manifest-summary.json").read_bytes())
    network, wire, digest, _ = local["profile"]
    require(network == manifest["network"] == "devnet-1", "expected the isolated paid Devnet")
    require(hashlib.sha256(Path(wire).read_bytes()).hexdigest() == digest == manifest["manifestSha256"],
            "paid genesis manifest pin differs")
    ports = [node["ports"]["json"] for node in local["node"]]
    require(len(ports) == len(set(ports)) == 4, "need four distinct local RPC ports")
    appdirs = [Path(next(arg.split("=", 1)[1] for arg in node["argv"] if arg.startswith("--appdir=")))
               for node in local["node"]]
    stores = [path.resolve(strict=True).stat() for path in appdirs]
    require(len({(info.st_dev, info.st_ino) for info in stores}) == 4, "peers share a data directory")

    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=port, timeout=10))) for port in ports]
        checked = observe(peers, block)
        checkpoint = checked["checkpoint"]
        require(checkpoint["genesis"] == manifest["genesis"] and checkpoint["params"] == manifest["consensusParamsId"]
                and checkpoint["schedule"] == manifest["consensusScheduleId"], "checkpoint consensus pins differ")
        rows = []
        for peer in peers:
            dag = peer.call("getBlockDagInfo")
            require(dag["network"] == network and dag["sink"] == block, "pause generation at the common checkpoint")
            header = peer.call("getBlock", {"hash": block, "includeTransactions": False})["block"]["header"]
            authority = read_view(peer, "tb1-committee")
            admission = read_view(peer, "mad2-admission", model)
            assignment = read_view(peer, "capital-assignment", bond)
            market = read_view(peer, "moe3-market", model)
            award_clock = read_award_clock(peer, checkpoint, award_claim, award_work) if award_claim is not None else None
            require(authority["selectedTip"] == admission["selectedBlock"] == assignment["tipBlock"] == market["selectedBlock"] == block,
                    "checkpoint moved during prerequisite reads")
            funds = peer.call("getUtxosByAddresses", {"addresses": [fee_address]})["entries"]
            bond_txid, bond_index = bond.rsplit(":", 1)
            candidates = [entry for entry in funds if not entry["utxoEntry"]["isCoinbase"]
                          and entry["utxoEntry"]["amount"] > 0
                          and entry["outpoint"] != {"transactionId": bond_txid, "index": int(bond_index)}]
            require(peer.call("getBlockDagInfo")["sink"] == block, "checkpoint moved during UTXO read")
            rows.append(dict(blueWork=header["blueWork"], bits=header["bits"], difficulty=dag["difficulty"],
                             pruningPoint=dag["pruningPointHash"], headerPruningPoint=header["pruningPoint"],
                             virtualDaa=dag["virtualDaaScore"], pastMedianTime=dag["pastMedianTime"], authority=authority, admission=admission,
                             assignment=assignment, market=market, awardClock=award_clock,
                             feeInputs=sorted(candidates, key=lambda entry: (entry["outpoint"]["transactionId"], entry["outpoint"]["index"]))))
    selected = rows[0]
    require(all(row == selected for row in rows), "checkpoint prerequisite views differ across the four peers")
    approved = selected["admission"]["model"]
    authority = selected["authority"]
    return dict(identity=checked, manifest=digest, capacityPolicy=manifest["capacityPolicy"], ledger=selected, prerequisites=dict(
        initialRecovery=authority["initialRecovery"]["state"] == "authorized",
        successorPlanPresent=bool(authority["scheduledTb1PlanId"]),
        protocolActive=authority["newFow1Panel"]["currentProtocolActive"],
        modelArtifactBound=bool(approved["containerBinding"]),
        mad2MiningAuthorized=approved["miningAuthorized"],
        marketOpened=selected["market"]["market"] is not None,
        activeBond=selected["assignment"]["bondActive"],
        confirmedNonCoinbaseFees=bool(selected["feeInputs"]),
        activeCapitalAssignment=any(row["model"] == model and row["amountSompi"] > 0 for row in selected["assignment"]["effective"]),
        selectedEpochAllocation=approved["selectedEpochAllocation"] is not None,
    ))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--block", required=True)
    parser.add_argument("--model", required=True)
    parser.add_argument("--bond", required=True)
    parser.add_argument("--fee-address", required=True)
    parser.add_argument("--award-claim", help="report second-clock evidence for a retained paid Claim")
    parser.add_argument("--award-work", help="FOW1 work id for --award-claim")
    parser.add_argument("--require-ready", action="store_true", help="fail if a paid-claim prerequisite is pending")
    args = parser.parse_args()
    if (args.award_claim is None) != (args.award_work is None):
        parser.error("--award-claim and --award-work must be supplied together")
    for value in (args.award_claim, args.award_work):
        if value is not None and (len(value) != 128 or any(c not in "0123456789abcdef" for c in value)):
            parser.error("award claim and work ids must each be 128 lowercase hex characters")
    report = inspect_checkpoint(args.directory, args.block, args.model, args.bond, args.fee_address, args.award_claim, args.award_work)
    print(json.dumps(report, indent=2))
    if args.require_ready:
        pending = [name for name, available in report["prerequisites"].items() if not available]
        if pending:
            parser.exit(1, "Pending checkpoint prerequisites: " + ", ".join(pending) + "\n")
