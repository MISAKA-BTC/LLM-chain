"""Verify archived isolated RFC-0006 first-recovery receipts offline, using public data."""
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


def verify(files, openssl):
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
    return dict(case="G15/TB1",observation="verified isolated first-recovery certificate and four native selected receipts",
                sourceCommit=profile["build"]["sourceCommit"],genesis=profile["genesis"],predecessor=original["planId"],
                oldExecReleaseDaa=old_release,originalWindow=[proposal["validFromDaa"],proposal["deadlineExclusiveDaa"]],
                seats=list(votes),review=review,certificateSha256=hashlib.sha256(certificate).hexdigest(),
                source=before["checkpoint"],inclusion=after["checkpoint"],gateComplete=False,
                unobserved=["original failed-round terminal and freeze/consume/signing journals",
                            "recovery uniqueness across subsequent history and reorg", "safe/settled frontiers and concurrent control transfer"])


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("manifest",type=Path);p.add_argument("--sha256",required=True)
    p.add_argument("--root",type=Path,required=True);p.add_argument("--openssl",default="openssl")
    args=p.parse_args()
    manifest=read_pinned((str(args.manifest),args.sha256))
    require(set(manifest)=={"profile","predecessor","calendar","before","after","packet"},"unexpected evidence set")
    files={}
    for key,item in manifest.items():
        require(set(item)=={"name","sha256"} and Path(item["name"]).name==item["name"],"expected local evidence basename")
        files[key]=read_pinned((str(args.root/item["name"]),item["sha256"]))
    print(json.dumps(verify(files,args.openssl),sort_keys=True,indent=2))


if __name__ == "__main__":
    main()
