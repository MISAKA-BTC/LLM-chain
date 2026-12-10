"""Verify archived isolated RFC-0006 first-recovery receipts offline, using public data."""
from contextlib import closing
import argparse
import hashlib
import importlib.util
import json
import struct
from pathlib import Path
from uuid import UUID

from g15_recovery_readback import eq, hex_id, read_pinned, require, uint
from tb1_common_recovery_request import (
    COMMON_RECOVERY_CONTEXT, COMMON_SIGNATURE_BYTES, GENESIS, KEY_BOUND_RECOVERY_CONTEXT,
    SHORT_DEVNET_STAGE_POLICY_ID, body_for, hash_bytes, verified_votes,
)


def transaction_id(tx):
    # Reuse the checked-in ordinary native transaction codec.
    folder = Path(__file__).parent / "isolated-resident-controller/same-claim/review-sources/key06-authority-v2"
    path = folder / "workspace/downstream_p2_audit_01/key06_primary_authority_v2_01/native_worker_wire.py"
    require(hashlib.sha256(path.read_bytes()).hexdigest() == "034973a4746a5b2e4672f1edb3afd3cad2671af0a9463f26ffe91bc85096554d",
            "ordinary transaction codec differs")
    spec = importlib.util.spec_from_file_location("g15_native_wire", path)
    wire = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(wire)
    require(tx["subnetworkId"] == wire.LIFECYCLE, "wrong recovery transaction subnetwork")
    return wire.transaction_id(dict(tx, id="0"*128))


def signature_rows(raw):
    require(len(raw) > 0 and raw[0] in (3, 4), "predecessor signature quorum missing")
    count = raw[0]
    step = 1 + COMMON_SIGNATURE_BYTES
    require(len(raw) == 1 + count * step, "noncanonical quorum carrier length")
    seats = [raw[1+i*step] for i in range(count)]
    require(seats == sorted(set(seats)) and max(seats) < 4, "duplicate, unordered or invalid authority seats")
    return {seat: raw[2+i*step:1+(i+1)*step] for i, seat in enumerate(seats)}


def peers(snapshot, identity, sink):
    nodes = snapshot["nodes"]
    require(len(nodes) == 4, "four peer observations required")
    ids = [UUID(row["peer"]) for row in nodes]
    require(len(set(ids)) == 4 and all(x.int for x in ids), "four distinct peer IDs required")
    cp = snapshot["checkpoint"]
    require(all(cp[k] == v for k, v in identity.items()) and uint(cp["blue"]) and uint(cp["daa"])
            and all(hex_id(cp[k], 128) for k in ("block","parent","palwCommitment","utxoCommitment","parentStateRoot")),
            "selected checkpoint differs")
    for row in nodes:
        require(all(row[k] == v for k,v in identity.items()) and row["sink"] == sink and uint(row["virtualDaa"])
                and row["virtualDaa"] >= cp["daa"], "peer observed another chain")
    return ids


def selected(before, after, profile, txid, assignment, duty, commitments, lower, upper):
    identity = {"genesis":profile["genesis"], "params":profile["consensusParamsId"], "schedule":profile["consensusScheduleId"]}
    a,b = before["checkpoint"], after["checkpoint"]
    rows = after["reviews"]
    require(len(rows) == 4 and all(eq(row, rows[0]) for row in rows), "four matching native CLI reviews required")
    r = rows[0]
    require(all(hex_id(r[k],128) for k in ("pinnedBlock","palwCommitment")) and r["pinnedBlock"] != b["block"],
            "missing post-recovery state commitment")
    require(a["block"] == b["parent"] and a["blue"] + 1 == b["blue"] and a["daa"] <= b["daa"]
            and lower <= b["daa"] < upper, "recovery did not follow its selected parent inside original window")
    require(peers(before,identity,a["block"]) == peers(after,identity,r["pinnedBlock"]), "source peer identities changed")
    require(r["verifiedRecoveryTransaction"] == txid and r["approvedAssignment"] == assignment and r["dutyAssignment"] == duty
            and eq(r["successorKeyCommitments"],commitments) and r["stateParent"] == r["recoveryBlock"] == b["block"]
            and eq(r["recoveryBlue"],b["blue"]) and eq(r["recoveryDaa"],b["daa"]), "native recovered assignment or block differs")
    return r


def retained_authorizations(entries, root, body, assignment, votes):
    """Compare only the original signers' public journal records and detached signatures."""
    names = {}
    for seat, signature in votes.items():
        prefix = f"node-{seat + 1}/journal/"
        names[prefix + "testnet12-rebootstrap-authorization-generation-1"] = body
        names[prefix + f"tb1-generation-1-{assignment}.sig"] = signature
    records = {}
    root = Path(root).resolve(strict=True)
    for entry in entries:
        name = entry["path"]
        if name not in names:
            continue
        expected = names[name]
        require(name not in records and eq(entry["size"], len(expected)), "duplicate or wrong journal extent")
        file = root / name
        require(file.resolve(strict=True) == file and file.stat().st_size == len(expected), "unexpected journal file")
        raw = file.read_bytes()
        digest = hashlib.sha256(raw).hexdigest()
        require(digest == entry["sha256"] and raw == expected, "journal differs from original selected authorization")
        records[name] = digest
    require(records.keys() == names.keys(), "missing original signer journal or signature")
    return records


def verify(files, openssl, preservation=None, root=None):
    profile, original, cal = files["profile"],files["predecessor"],files["calendar"]
    require(profile["network"] == "devnet-1" and profile["genesis"] != GENESIS and profile["capacityPolicy"] == SHORT_DEVNET_STAGE_POLICY_ID
            and profile["build"]["privateIntegrationConfig"] is True and profile["build"]["privateIntegrationClock"] is True
            and hex_id(profile["build"]["sourceCommit"],40), "expected isolated short-window devnet provenance")
    proposal = cal["proposal"]
    require(eq(proposal["ruleset"],dict(baseConsensusParamsId=profile["predecessorParamsId"],initialRecoveryActivationDaa=profile["recoveryDaa"],
            commonRolesActivationDaa=profile["recoveryDaa"],stagePolicyId=profile["capacityPolicy"])), "profile or original activation differs")
    manifest = bytes.fromhex(original["planBorshHex"])
    require(len(manifest)==10520 and hash_bytes("MISAKA/private/TB1/isolated-bootstrap/v1",manifest).hex()
            == original["planId"] == cal["predecessor"] == profile["predecessorPlan"], "wrong original plan or authority")
    old_release = struct.unpack_from("<Q",manifest,64+4*2592+6*8)[0]
    require(cal["genesis"] == profile["genesis"] and eq(cal["generation"],1) and cal["context"] == KEY_BOUND_RECOVERY_CONTEXT,
            "unexpected recovery generation or signature domain")
    base = body_for(proposal,old_release,genesis=cal["genesis"],predecessor=original["planId"])
    bindings = cal["successorKeyBindings"]
    require(len(bindings)==4 and eq([row["seat"] for row in bindings],list(range(4))), "incomplete successor key bindings")
    for index,row in enumerate(bindings):
        require(all(row[k]==proposal["seats"][index][k] for k in ("operator","transactionId","index")), "substituted successor")
    keys = [r["keyCommitment"] for r in bindings]
    require(all(hex_id(key,128) for key in keys) and len(set(keys))==4, "missing or repeated successor key")
    body = base + b"".join(bytes.fromhex(k) for k in keys)
    assignment,duty = hash_bytes(KEY_BOUND_RECOVERY_CONTEXT,body).hex(),hash_bytes(COMMON_RECOVERY_CONTEXT,base).hex()
    require(cal["assignment"] == assignment and cal["dutyAssignment"] == duty and eq(cal["bodyBytes"],len(body)), "reconstructed authority differs")
    packet = files["packet"]; before,after = files["before"],files["after"]
    require(packet["genesis"] == profile["genesis"] and packet["pinned_block"] == before["checkpoint"]["block"]
            and packet["source_parent"] == before["checkpoint"]["parent"] and len(packet["transactions"])==1, "funded packet lineage differs")
    tx = packet["transactions"][0]
    txid = transaction_id(tx)
    certificate = bytes.fromhex(tx["payload"])
    prefix = b"TB1RCV03"+body+manifest
    require(certificate.startswith(prefix), "signed body, original authority or carrier differs")
    votes=signature_rows(certificate[len(prefix):])
    verified_votes(body,manifest,votes,b"",assignment,openssl)
    review = selected(before,after,profile,txid,assignment,duty,keys,proposal["validFromDaa"],proposal["deadlineExclusiveDaa"])
    result = dict(case="G15/TB1",observation="verified isolated first-recovery certificate and four native selected receipts",
                sourceCommit=profile["build"]["sourceCommit"],genesis=profile["genesis"],predecessor=original["planId"],
                oldExecReleaseDaa=old_release,originalWindow=[proposal["validFromDaa"],proposal["deadlineExclusiveDaa"]],
                seats=list(votes),review=review,certificateSha256=hashlib.sha256(certificate).hexdigest(),
                source=before["checkpoint"],inclusion=after["checkpoint"],gateComplete=False,
                unobserved=["original failed-round terminal and freeze/consume/signing journals",
                            "recovery uniqueness across subsequent history and reorg", "safe/settled frontiers and concurrent control transfer"])
    if preservation is not None:
        pin = preservation["checkpoint"]["pin"]
        cp = pin["checkpoint"]
        identity = {k: before["checkpoint"][k] for k in ("genesis", "params", "schedule")}
        peers(pin, identity, cp["block"])
        require(cp["blue"] > after["checkpoint"]["blue"] and cp["daa"] >= proposal["deadlineExclusiveDaa"],
                "preservation snapshot must follow the original recovery window")
        result["firstRecoverySigningJournals"] = dict(
            preservationBlock=cp["block"], blue=cp["blue"], daa=cp["daa"], seats=sorted(votes),
            records=retained_authorizations(preservation["files"], root, body, assignment, votes))
        result["unobserved"][0] = "original failed-round terminal, freeze/consume and original round signing journals"
    return result


def selected_recovery_history(peer, genesis, tip, recovery, max_blocks):
    """Resolve every accepted ID to a body on this selected history, including merge-set bodies."""
    from protected_claim_observation import chain_read

    require(hex_id(tip, 128) and max_blocks > 0, "invalid history tip or block bound")
    def check_tip():
        require(peer.call("getBlockDagInfo")["sink"] == tip, "archive selected tip changed")
    check_tip()
    path = chain_read(peer, genesis, max_blocks, tip=tip)
    selected_blocks = [genesis, *path["addedChainBlockHashes"]]
    require(len(selected_blocks) <= max_blocks and tip != genesis and selected_blocks[-1] == tip, "missing selected history")
    parents = dict(zip(selected_blocks[1:], selected_blocks))
    groups = path["acceptedTransactionIds"]
    require([g["acceptingBlockHash"] for g in groups] == selected_blocks[1:],
            "acceptance groups do not cover the selected history")
    accepted = {}
    for group in groups:
        block = group["acceptingBlockHash"]
        for txid in group["acceptedTransactionIds"]:
            require(txid not in accepted, "duplicate selected acceptance")
            accepted[txid] = block

    pending = list(selected_blocks)
    scheduled = set(pending)
    unresolved = set(accepted)
    recovery_blocks = {}
    while pending:
        block = pending.pop()
        body = peer.call("getBlock", dict(hash=block, includeTransactions=True))["block"]
        view = body["verboseData"]
        require(body["header"]["hash"] == block and body["transactions"], "archive block body missing")
        if block in parents:
            require(view["selectedParentHash"] == parents[block], "archive selected parent differs")
        for side in view["mergeSetBluesHashes"] + view["mergeSetRedsHashes"]:
            if side not in scheduled:
                require(len(scheduled) < max_blocks, "merge-set history exceeds scan bound")
                scheduled.add(side)
                pending.append(side)
        for tx in body["transactions"]:
            txid = tx["verboseData"]["transactionId"]
            unresolved.discard(txid)
            if txid in accepted and bytes.fromhex(tx["payload"]).startswith(b"TB1RCV"):
                recovery_blocks.setdefault(txid, set()).add(block)
    check_tip()
    require(not unresolved, "accepted transaction missing from archived bodies")
    target = recovery["verifiedRecoveryTransaction"]
    require(set(recovery_blocks) == {target} and recovery["recoveryBlock"] in recovery_blocks[target]
            and accepted[target] == recovery["pinnedBlock"], "initial recovery acceptance differs")
    return dict(selectedTip=tip, selectedBlocksAfterGenesis=len(parents), blocksRead=len(scheduled),
                acceptedTransactions=len(accepted), recoveryTransaction=target, acceptedAt=accepted[target])


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("manifest",type=Path);p.add_argument("--sha256",required=True)
    p.add_argument("--root",type=Path,required=True);p.add_argument("--openssl",default="openssl")
    p.add_argument("--preservation", type=Path, help="optional stopped-fleet file inventory for the original authorities")
    p.add_argument("--preservation-sha256")
    p.add_argument("--archive-port", type=int, help="local archival RPC for a complete selected-history check")
    p.add_argument("--history-tip", help="expected selected block hash at the archive RPC")
    p.add_argument("--max-history-blocks", type=int, help="bound including genesis and merge-set blocks")
    args=p.parse_args()
    history_args = (args.archive_port, args.history_tip, args.max_history_blocks)
    if any(v is not None for v in history_args) and not all(v is not None for v in history_args):
        p.error("supply all three archive history arguments")
    if bool(args.preservation) != bool(args.preservation_sha256):
        p.error("supply both preservation arguments")
    archive = read_pinned((str(args.preservation), args.preservation_sha256)) if args.preservation else None
    manifest=read_pinned((str(args.manifest),args.sha256))
    require(set(manifest)=={"profile","predecessor","calendar","before","after","packet"},"unexpected evidence set")
    files={}
    for key,item in manifest.items():
        require(set(item)=={"name","sha256"} and Path(item["name"]).name==item["name"],"expected local evidence basename")
        files[key]=read_pinned((str(args.root/item["name"]),item["sha256"]))
    result = verify(files, args.openssl, archive, args.root)
    if archive is not None:
        result["firstRecoverySigningJournals"]["preservationSha256"] = args.preservation_sha256
    if args.archive_port is not None:
        from misaka_wrpc_json import WsRpc
        with closing(WsRpc(port=args.archive_port,timeout=120)) as peer:
            result["selectedRecoveryHistory"] = selected_recovery_history(
                peer, result["genesis"], args.history_tip, result["review"], args.max_history_blocks)
        result["unobserved"][1] = "recovery uniqueness after a separately observed reorg"
    print(json.dumps(result,sort_keys=True,indent=2))


if __name__ == "__main__":
    main()
