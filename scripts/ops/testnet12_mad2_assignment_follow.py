"""Reconcile one signed T12 assignment without signing, sending or modifying its journal."""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import os
from pathlib import Path

import testnet12_mad2_assignment as owner
from testnet12_mad2_assignment import c, capital, canonical, gate, private_directory, read_record, require, same
from testnet12_mad2_producer import START, SPAN, SEASONING, epoch, sample
from testnet12_selected_carrier import receipt
from testnet12_signed_action import observe_group


def assignment_state(cp, row, model, accepted, term):
    selected, now = epoch(cp["daa"]), epoch(cp["nowDaa"])
    require(row["kind"] == "palwCapitalAssignment" and row["tipBlock"] == cp["block"]
            and row["nowDaa"] == cp["nowDaa"] and row["bond"] == c.REGISTRANT_BOND and row["bondActive"] is True
            and same(row["fence"], dict(status="active", fromDaa=START, allocationFromDaa=START, allocationEpoch=now))
            and model["model"] == c.CLASS and model["activeContainerRegistrantBond"] == c.REGISTRANT_BOND
            and same(model["selectedAllocationEpoch"], selected)
            and model["nextAllocationBoundaryDaa"] == START+(selected+1)*SPAN, "wrong selected assignment clock or owner")
    allocation = model["selectedEpochAllocation"]
    if allocation is not None:
        require(same(allocation["epoch"], selected) and allocation["epochStartDaa"] == START+selected*SPAN
                and gate.uint(allocation["availableSompi"])
                and (allocation["availableBlockUnits"] is None or gate.uint(allocation["availableBlockUnits"])),
                "wrong selected model allocation")
    result = dict(selectedEpoch=selected, candidateEpoch=now, allocation=allocation, workerVerified=False)
    if accepted is None:
        require(row["assigned"] is False and all(row[k] is None for k in (
                "sequence","pendingSinceEpoch","effective","pending","pendingPromotionEpoch","pendingPromotionDaa")),
                "unreconciled assignment already recorded")
        return dict(result, phase="notObserved")
    since = epoch(accepted["acceptingDaa"])
    promotion = since+1+SEASONING
    due = START+promotion*SPAN
    require(accepted["acceptingDaa"] <= cp["daa"] and row["assigned"] is True and same(row["sequence"], 1)
            and same(row["pendingSinceEpoch"], since), "different or superseded assignment")
    vector = [dict(model=c.CLASS, amountSompi=term["assignmentSompi"])]
    if selected < promotion:
        require(same(row["pending"], vector) and row["effective"] == []
                and same(row["pendingPromotionEpoch"], promotion) and row["pendingPromotionDaa"] == due,
                "different pending amount or activation")
        phase = "pending"
    else:
        require(same(row["effective"], vector) and row["pending"] is row["pendingPromotionEpoch"]
                is row["pendingPromotionDaa"] is None, "assignment not effective at selected epoch")
        phase = "effective"
    # An effective vector need not yield a positive allocation or a usable Job.
    return dict(result, phase=phase, promotionDaa=due, submittedEpoch=since)


def original(db):
    root = db.with_name(db.name+"."+owner.NAME)
    private_directory(root)
    req, signed = (read_record(root/name) for name in ("intent.json","signed.json"))
    require(same(read_record(root/"completed.json"), dict(sha256=sha256(canonical(signed)).hexdigest())),
            "changed original assignment")
    owner.verify(req, signed, controller=True)
    record = owner.send_record(req, signed, read_record(root/"submit.json").get("delivery"))
    require(same(read_record(root/"submit.json"), record), "changed original assignment submission")
    reply = root/"response.json"
    if os.path.lexists(reply):
        require(same(read_record(reply), owner.acknowledged(record)), "wrong saved assignment response")
    return req, record, os.path.lexists(reply)


def balances(peer, cp, term, record, accepted):
    points = [term["input"], record["transactionId"]+":0", c.REGISTRANT_BOND]
    view = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=points))
    require(view["available"] is True and view["sink"] == cp["block"] and gate.uint(view["virtualDaa"])
            and view["virtualDaa"] == cp["virtualDaa"] and view["reserveBalances"] == []
            and [r["outpoint"] for r in view["outpoints"]] == points, "wrong assignment balance snapshot")
    fee, change, bond = view["outpoints"]
    require(bond["present"] is True and gate.uint(bond["amount"]) and bond["amount"] >= term["assignmentSompi"],
            "registrant collateral missing")
    require(gate.uint(record["feeSompi"]) and 0 < record["feeSompi"] <= term["maxFeeSompi"],
            "assignment fee exceeds approved maximum")
    coin, spent = (change, fee) if accepted else (fee, change)
    require(coin["present"] is True and spent["present"] is False and same(coin["scriptVersion"], 0)
            and coin["scriptHex"] == c.SCRIPT[4:] and gate.uint(coin["amount"])
            and coin["amount"] == term["inputSompi"]-(record["feeSompi"] if accepted else 0),
            "assignment input or change needs reconciliation")
    return dict(unspent=coin["outpoint"], value=coin["amount"], bondAmount=bond["amount"])


def collect(args, peers, *, observe, inspect_producer=False):
    """Require four stable services and the same actual approval as the signed packet."""
    from smol_fee_budget import fee_writer, check_unreserved
    db = Path(args.db).resolve(strict=True)
    term = capital.terms()
    with fee_writer(db, preparing=True):
        req, record, acknowledged = original(db)
        check_unreserved(db, set(), {term["input"]})
    live = observe()
    pinned = capital.observation_point(live)

    def checked():
        report = observe()
        require(same(pinned, capital.observation_point(report)), "changed assignment service or decision")
        return report

    decision = capital.decision(args, peers, observe=checked)
    require(decision["candidateMiningAuthorized"] is True and capital.market_ready(decision) and len(peers) == 4
            and decision["selectedTip"] == pinned["checkpoint"]["block"] and decision["matchingPeers"] == 4
            and all(req[k] == decision[k] for k in ("descriptor","decisionBlock","decisionMarker"))
            and all(req["profile"][k] == pinned["checkpoint"][k] for k in gate.IDENTITY), "different assignment decision")

    def read(peer):
        who, cp, parents = capital._pin(peer, req["profile"])
        # Match the selected header and prospective clock to the enclosing
        # admission observation, not just to the other assignment readers.
        header = ("block", "parent", "daa", "blue", "palwCommitment", "utxoCommitment")
        require(cp["daa"] >= req["daa"] and all(same(cp[k], pinned["checkpoint"][k]) for k in header)
                and len(pinned["nodes"]) == 4 and all(n["sink"] == cp["block"]
                    and same(n["selectedDaa"], cp["daa"]) and same(n["virtualDaa"], cp["virtualDaa"])
                    for n in pinned["nodes"]), "wrong assignment tip or virtual clock")
        observed = observe_group(peer, req["tip"], cp["block"],
                                 [(record["transactionId"], record["signedHash"])], verify=receipt)
        accepted, = observed["receipts"]
        require(isinstance(parents, list) and parents and all(gate.digest64(h) for h in parents)
                and len(set(parents)) == len(parents), "invalid assignment virtual parents")
        admission = capital._view(peer, "mad2-admission", c.CLASS)
        require(admission["kind"] == "palwMad2Admission" and admission["authorityEnrolled"] is True
                and admission["selectedBlock"] == cp["block"] and same(admission["selectedDaa"], cp["daa"])
                and same(admission["nowDaa"], cp["nowDaa"]), "different assignment admission point")
        model = admission["model"]
        require(capital.model_digest(model) == decision["modelViewSha256"] and model["stopped"] is model["burnPaused"] is False,
                "different selected model or paused assignment")
        row = capital._view(peer, "capital-assignment", c.REGISTRANT_BOND)
        state = assignment_state(cp, row, model, accepted, term)
        coins = balances(peer, cp, term, record, accepted)
        if inspect_producer:
            require(accepted is not None, "producer check requires a selected assignment")
            state["producer"] = sample(peer, cp, model, coins["bondAmount"], (who, cp, parents))
        require(same(capital._pin(peer, req["profile"]), (who, cp, parents)), "assignment reader changed")
        return who, dict(point=cp, virtualParents=sorted(parents), acceptance=accepted, state=state, coins=coins)

    def recheck(peer, reading):
        # The outer admission sweep does not include virtual parent sets.
        # A merge on an early responder need not change its selected sink.
        who, cp, parents = capital._pin(peer, req["profile"])
        earlier, state = reading
        require(same(who, earlier) and same(cp, state["point"]) and same(sorted(parents), state["virtualParents"]),
                "assignment reader changed after fleet observation")

    with ThreadPoolExecutor(4) as pool:
        readings = list(pool.map(read, peers))
        if inspect_producer:
            list(pool.map(recheck, peers, readings))
    first = readings[0][1]
    require(len({who["peer"] for who,_ in readings}) == 4
            and {who["peer"]:who["importEpoch"] for who,_ in readings} ==
            {n["peer"]:n["importEpoch"] for n in pinned["nodes"]}
            and all(same(first, data) for _, data in readings), "different assignment readers or balances")
    checked()
    return dict(first, matchingPeers=4, cliAcknowledged=acknowledged, resendAuthorized=False,
                transactionId=record["transactionId"], acceptanceVerified=first["acceptance"] is not None)
