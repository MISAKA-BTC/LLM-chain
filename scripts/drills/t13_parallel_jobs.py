"""Read B05 overlap and progress on a live Minimal v2 Devnet.

Capture with two accepted Originals before either Final. Repeat with --previous
when the second reaches Final while the first is still unresolved. No signing
or fault injection. Does not assert autonomy, shared-bond isolation or profit.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path
import sys

from t13_market_rewards import BASE, CLAIM, PaidPeerRpc, hash64, local_fleet, pin, read_file, require, resident, selected
from t13_reinvestment import offer_from_wire
import testnet12_selected_carrier as carrier

SCHEMA = "t13-parallel-jobs-v1"
CYCLE = "minimal-resident-cycle-v1"
LIFECYCLE = "4b" + "00"*19
integer = resident.integer


def funding(peer, offer, tip):
    """Identify the Job packet using native message metadata, then check the whole accepted transaction."""
    at = offer["accepted"]
    block = hash64(at["block"])
    body = peer.call("getBlock", dict(hash=block, includeTransactions=True))["block"]
    header, meta = body["header"], body["verboseData"]
    require(meta["hash"] == header["hash"] == block and meta["isChainBlock"] is True
            and header["blueScore"] == integer(at["blue"]) and header["daaScore"] == integer(at["daa"]),
            "Job submission left the selected chain")
    size = integer(offer["signingMessageBytes"], 14, 12+16384)
    target = offer["signingMessageSha256"]
    resident.hash32(target)
    matches = []
    for tx in body["transactions"]:
        if tx["subnetworkId"] != LIFECYCLE:
            continue
        raw = carrier.raw(tx["payload"])
        if len(raw) == size + 3*4627 and hashlib.sha256(raw[:size]).hexdigest() == target:
            require(offer_from_wire(raw) == offer["id"], "accepted packet has a different Offer ID")
            matches.append(tx)
    require(len(matches) == 1, "missing or ambiguous Job transaction")
    return transaction(peer,body,block,matches[0],tip)


def original_debit(peer, original, txid, tip):
    """The Original fee is a separate debit from the fee for publishing a Job."""
    block = hash64(original["block"])
    require(original["accepted"]["block"] == block, "different Original block")
    body = peer.call("getBlock", dict(hash=block, includeTransactions=True))["block"]
    matches = [tx for tx in body["transactions"] if tx["verboseData"]["transactionId"] == hash64(txid)]
    require(len(matches) == 1 and matches[0]["subnetworkId"] == LIFECYCLE and len(matches[0]["inputs"]) == 1
            and len(matches[0]["outputs"]) == 1, "missing or ambiguous Original debit")
    return transaction(peer,body,block,matches[0],tip)


def transaction(peer, body, block, tx, tip):
    txid = hash64(tx["verboseData"]["transactionId"])
    signed = hash64(tx["verboseData"]["hash"])
    require(carrier.verify_body(body, block, txid, signed), "Job body differs from signed transaction")
    receipt = carrier.receipt(peer, block, tip, txid, signed)
    require(receipt and receipt["parent"] == block and receipt["sources"] == [block],
            "Job transaction lacks unique direct selected acceptance")
    points = []
    for entry in tx["inputs"]:
        point = entry["previousOutpoint"]
        points.append((hash64(point["transactionId"]), integer(point["index"], 0, 2**32-1)))
    require(points and len(set(points)) == len(points), "Job fee input missing or repeated")
    return dict(receipt=receipt, inputs=[list(point) for point in points])


def distinct(jobs):
    a, b = jobs
    for field in ("id", "job", "rewardReservation", "signingMessageSha256"):
        require(a["offer"][field] != b["offer"][field], "same Job, packet or reward reservation")
    for field in ("work", "reservation"):
        require(a["original"][field] != b["original"][field], "same Original, Work or EXEC reservation")
    require(integer(a["offer"]["accepted"]["blue"]) < integer(b["offer"]["accepted"]["blue"])
            and integer(a["offer"]["acceptedClockMs"]) <= integer(b["offer"]["acceptedClockMs"]),
            "Job order reversed")
    legs = [[job["fees"],job["originalFees"]] for job in jobs]
    transactions = [{leg["receipt"]["transactionId"] for leg in pair} for pair in legs]
    inputs = [[tuple(point) for leg in pair for point in leg["inputs"]] for pair in legs]
    all_inputs = inputs[0] + inputs[1]
    require(len(transactions[0] | transactions[1]) == 4 and len(all_inputs) == len(set(all_inputs))
            and all(tx not in transactions[1-side] for side in (0,1) for tx,_ in inputs[side]),
            "shared or directly chained fee inputs")


def read_pair(peer, node, cp, network, claims, earlier):
    tip = cp["block"]
    roots = set()
    clock = set()

    def view(kind, key):
        reply = peer.call("getPalwFenceSchedule", dict(view=kind,key=f"{tip}/{key}"))
        doc = resident.checked_view(reply,kind,tip,dict(network=network))
        require(doc["found"] and integer(doc["importEpoch"]) == node["importEpoch"]
                and integer(doc["selectedBlue"]) == cp["blue"] and integer(doc["selectedDaa"]) == cp["daa"],
                "missing native Job or checkpoint changed")
        roots.add(doc["nativePostStateRoot"])
        clock.add(integer(doc["rateClockAbsoluteMs"]))
        require(len(roots) == len(clock) == 1, "different Job roots or clocks")
        return doc["state"]

    def point(data):
        current = selected(peer,hash64(data["block"]))
        require(current["blue"] == integer(data["blue"]) <= cp["blue"]
                and current["daa"] == integer(data["daa"]) <= cp["daa"], "different selected Job history")
        return current

    if earlier:
        old = earlier["checkpoint"]
        saved = selected(peer,old["block"])
        require(all(old[k] == v for k,v in saved.items()) and old["blue"] < cp["blue"],
                "earlier checkpoint moved or did not advance")
        page = peer.call("getVirtualChainFromBlock", dict(startHash=old["block"],
                         includeAcceptedTransactionIds=False, minConfirmationCount=None))
        require(page["removedChainBlockHashes"] == [] and page["addedChainBlockHashes"],
                "overlap no longer selected")
        child = selected(peer,hash64(page["addedChainBlockHashes"][0]))
        require(child["parent"] == old["block"] and child["blue"] <= cp["blue"]
                and child["palwCommitment"] == earlier["observation"]["root"],
                "overlap post-state lacks selected child commitment")
    jobs, states = [], []
    for index, claim in enumerate(claims):
        row = view(CLAIM, claim)
        require("failedReview" in row and "workFaultId" in row
                and row["failedReview"] is None and row["workFaultId"] is None,
                "missing failure status, failed review or work fault")
        o, lease, original = row["offer"], row["lease"], row["original"]
        require(row["claim"] == claim and o["version"] == 2 and o["minimalReview"] is True
                and row["ownerWorkAdmissionPending"] is False and hash64(row["candidateSet"]["id"])
                and o["lease"] == lease["id"] and o["profile"] == lease["profile"]
                and integer(lease["firstSequence"]) <= integer(o["sequence"]) < integer(lease["endSequenceExclusive"])
                and hash64(o["class"]) == original["model"] != BASE and integer(o["reservedRewardSompi"]) > 0
                and o["originalFeeReleased"] is False, "unadmitted or mismatched paid Job")
        for field in ("id","job","rewardReservation","feePayer"):
            hash64(o[field])
        phase = o["phase"]
        require(phase["kind"] == "exec-bound" and hash64(phase["close"]) == original["executionAnchor"]
                and integer(phase["slot"]) == integer(original["execSlot"])
                and hash64(phase["reservation"]) == original["reservation"], "different EXEC binding")
        for field in ("block","work"):
            hash64(original[field])
        cycle = view(CYCLE, f'{lease["id"]}/{o["sequence"]}')
        resident.checked_cycle(cycle,row)
        if "intakeAtAcceptance" in o or lease.get("leaseVersion") == 4:
            intake = o["intakeAtAcceptance"]
            require(intake["windowConfirmed"] is True and intake["reason"] is None
                    and intake["roleAssignment"] == lease["roleAssignment"] and intake["roleEpoch"] == lease["roleEpoch"]
                    and intake["certificateBlock"] == lease["sourceAnchor"], "unconfirmed historical authority")
        start, close, admission = point(o["accepted"]), point(cycle["exec"]["accepted"]), point(original["accepted"])
        require(start["blue"] < close["blue"] < admission["blue"], "unexpected Job, EXEC or Original order")
        if earlier and index == 1:
            resident.checked_claim(row,claim,next(iter(clock)))
            final = selected(peer,hash64(row["nativeFinal"]["block"]))
            require(earlier["checkpoint"]["blue"] < final["blue"] <= cp["blue"], "Final outside observed interval")
        else:
            require(all(row[k] is None for k in ("nativeFinal","actualIssuance","courtTerminal","expiredUnissuedRight"))
                    and row["feeFinalization"] is None and row["reservation"]
                    and row["reservation"]["live"] is True and row["reservation"]["open"] is True,
                    "expected an unresolved Job with a live open reservation")
        hash64(o["originalFeePaid"])
        jobs.append(dict(claim=claim,offer=resident.offer_identity(o), lease=resident.lease_identity(lease),
                         candidateSet=row["candidateSet"], original=original, cycle=resident.cycle_identity(cycle,row),
                         fees=funding(peer,o,tip), originalFees=original_debit(peer,original,o["originalFeePaid"],tip)))
        states.append(dict(dualApproval=row["dualApproval"], publicWindow=row["publicWindow"],
                           nativeFinal=row["nativeFinal"],courtTerminal=row["courtTerminal"],
                           reservation=row["reservation"], expiredUnissuedRight=row["expiredUnissuedRight"],
                           actualIssuance=row["actualIssuance"], ownCertification=row["ownCertification"],
                           originalFeePaid=o["originalFeePaid"],feeFinalization=row["feeFinalization"]))
    distinct(jobs)
    require(states[0]["originalFeePaid"] != states[1]["originalFeePaid"], "shared Original fee transaction")
    if earlier:
        require(resident.canonical(jobs) == resident.canonical(earlier["observation"]["jobs"]),
                "Job identity, inputs or execution history changed")
        for prior,current in zip(earlier["observation"]["states"],states,strict=True):
            for key in ("dualApproval","publicWindow","originalFeePaid"):
                require(prior[key] is None or prior[key] == current[key], "earlier Job progress was lost")
        require(next(iter(clock)) >= earlier["observation"]["clockMs"], "native clock regressed")
    return dict(root=next(iter(roots)), clockMs=next(iter(clock)),jobs=jobs, states=states)


def collect(peers, manifest, activation, first, second, previous=None):
    claims = [hash64(first),hash64(second)]
    require(first != second, "expected distinct Claims")
    tip = hash64(peers[0].call("getBlockDagInfo")["sink"])
    start = pin(peers,tip,manifest)
    cp = start["checkpoint"]
    nodes = [dict(peer=n["peer"],importEpoch=n["importEpoch"]) for n in start["nodes"]]
    network = dict(genesis=cp["genesis"],params=cp["params"],schedule=cp["schedule"],minimalActivation=hash64(activation))
    scope = dict(schema=SCHEMA,manifest=manifest["manifestSha256"],network=network,nodes=nodes,claims=claims)
    if previous is not None:
        require(previous["stage"] == "overlap" and all(previous[k] == v for k,v in scope.items())
                and len(previous["observation"]["states"]) == 2 and all(s["nativeFinal"] is None
                    and s["courtTerminal"] is None and s["feeFinalization"] is None and s["actualIssuance"] is None
                    and s["expiredUnissuedRight"] is None and s["reservation"]["live"] is True
                    and s["reservation"]["open"] is True for s in previous["observation"]["states"]),
                "different or resolved prior pair")
    with ThreadPoolExecutor(max_workers=len(peers)) as pool:
        results = list(pool.map(lambda pair:read_pair(*pair,cp,network,claims,previous),zip(peers,nodes,strict=True)))
    require(all(resident.canonical(r) == resident.canonical(results[0]) for r in results), "Job pair disagreement")
    end = pin(peers,tip,manifest)
    require(end["nodes"] == start["nodes"] and end["checkpoint"] == cp, "pair checkpoint moved")
    return dict(scope,stage="overlap" if previous is None else "second_final",checkpoint=cp,observation=results[0],
                unattended="not_checked", faultIsolation="not_checked", fundingAncestry="not_checked")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory",type=Path)
    parser.add_argument("--eight",action="store_true")
    for name in ("activation","first","second"):
        parser.add_argument(name)
    parser.add_argument("output",type=Path)
    parser.add_argument("--previous",type=Path)
    parser.add_argument("--previous-sha256")
    args = parser.parse_args()
    previous, digest = read_file(args.previous) if args.previous else (None,None)
    require(digest == args.previous_sha256, "wrong previous overlap digest")
    manifest,_,ports = local_fleet(args.directory,eight=args.eight)
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(PaidPeerRpc("127.0.0.1",port,timeout=10))) for port in ports]
        result = collect(peers,manifest,args.activation,args.first,args.second,previous)
    raw = resident.canonical(dict(result,previousSha256=digest)) + b"\n"
    with args.output.open("xb") as out:
        out.write(raw)
    print(json.dumps(dict(stage=result["stage"],sha256=hashlib.sha256(raw).hexdigest(),unattended="not_checked")))


if __name__ == "__main__":
    try:
        main()
    except (OSError,ImportError,RuntimeError,ValueError,TypeError,KeyError,AttributeError,IndexError) as exc:
        sys.exit(f"NOT VERIFIED: {exc}")
