"""Reconcile the first registered SmolLM2 decision on four running Testnet12 services.

The controller uses its retained proposal and vote, without signing or sending.
Call collect with the same four peers and running.collect observer as ballots.collect.
"""
from concurrent.futures import ThreadPoolExecutor

import smol_admission_carriers as c
from smol_fee_budget import fee_writer, lookup, lookup_packet, check_funded_enrollment
from testnet12_mad2_ballots import check_evidence, model_window, registered_point, verify_quorum
from testnet12_mad2_follow import SERVICE_SEATS, model_digest
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import gate, require


def authenticated_slots(manifest, vote):
    """Read the three original signatures from the retained transaction itself."""
    payload = vote["transaction"]["payload"]
    wire = bytes.fromhex(payload)
    stride = 4 + 4627
    require(len(wire) == 24346, "wrong first quorum length")
    tail = wire[-3*stride:]
    rows = [dict(slot=int.from_bytes(tail[i:i+4], "big"), signatureHex=tail[i+4:i+stride].hex())
            for i in range(0, len(tail), stride)]
    request = dict(anchor=vote["anchor"], expectedCommitment=vote["commitment"], yes=vote["yes"],
                   operation=dict(action="assemble", votes=rows))
    require(verify_quorum(manifest, request) == (vote["decisionMarker"], payload), "different signed quorum")
    return [r["slot"] for r in rows]


def check_receipt(point, status, report, proposal, vote):
    """Check this generation. A later proposal or an older effective YES cannot substitute."""
    model = report["model"]
    now = max(point["virtual"], point["daa"] + 1)
    require(all(type(model[k]) is bool and model[k] is status[k] for k in ("authorized", "miningAuthorized", "stopped")),
            "inconsistent authorization summary")
    require(report["kind"] == "palwMad2Admission" and report["selectedBlock"] == point["tip"]
            and gate.uint(report["selectedDaa"]) and report["selectedDaa"] == point["daa"]
            and gate.uint(report["nowDaa"]) and report["nowDaa"] == status["nowDaa"] == now
            and report["commonAdmissionActive"] is status["commonAdmissionActive"] is True
            and model["model"] == c.CLASS and model_digest(model) == status["modelViewSha256"],
            "different decision point or model view")
    latest, decision = model["latestProposal"], model["latestDecision"]
    yes = vote["yes"]
    require(type(yes) is bool and isinstance(latest, dict) and isinstance(decision, dict)
            and latest["state"] == ("BFT_APPROVED" if yes else "REJECTED_BY_VOTE")
            and model["latestProposalConflictingQuorums"] is None
            and gate.uint(latest["generation"]) and latest["generation"] == proposal["generation"]
            and gate.uint(latest["deadlineExclusive"]) and latest["deadlineExclusive"] == proposal["deadlineExclusive"]
            and latest["anchor"] == vote["anchor"] == decision["anchor"] and decision["yes"] is yes
            and latest["decisionBlock"] == decision["block"] and gate.digest64(decision["block"])
            and decision["marker"] == vote["decisionMarker"]
            and same(decision["authority"], dict(point["authority"], block=point["registration"])),
            "wrong or unresolved first decision")
    check_evidence(point["activation"], proposal["deadlineExclusive"], model["latestEvidenceUntilExclusive"])
    if yes:
        require(all(same(model["effectiveAdmission"+suffix], decision[field]) for suffix, field in (
            ("Yes", "yes"), ("Block", "block"), ("Authority", "authority"), ("Opening", "opening"),
            ("Anchor", "anchor"), ("Marker", "marker"))), "decision is not the effective YES")


def check_lineage(peer, point, accepted_at, receipt):
    # A same-DAA fork cannot be distinguished by sorting three DAA scores.
    path = peer.call("getVirtualChainFromBlock", dict(startHash=point["registration"],
                     includeAcceptedTransactionIds=False, minConfirmationCount=None))
    blocks = path["addedChainBlockHashes"]
    require(path["removedChainBlockHashes"] == [] and blocks and blocks[-1] == point["tip"]
            and blocks[0] == accepted_at and point["registration"] not in blocks
            and all(gate.digest64(b) for b in blocks) and len(set(blocks)) == len(blocks),
            "changed first registration branch")
    positions = {b: i for i, b in enumerate(blocks)}
    proposal = positions.get(receipt["proposalBlock"], -1)
    decision = positions.get(receipt["decisionBlock"], -1)
    require(0 <= proposal < decision < len(blocks)-1
            and blocks[proposal+1] == receipt["proposalAcceptingBlock"]
            and blocks[decision+1] == receipt["decisionAcceptingBlock"],
            "proposal and decision do not share the selected registration history")


def collect(args, peers, *, observe):
    """Require stable services and full opening, signature and inclusion agreement at one selected tip."""
    require(len(peers) == 4, "four decision readers required")
    manifest = SERVICE_SEATS.read_bytes()
    with fee_writer(args.db, preparing=True):
        enrollment, proposal, vote = (lookup_packet(args.db, s) for s in ("enrollment", "proposal", "vote"))
        check_funded_enrollment(enrollment)
        for stage, txid, tx in zip(("proposal", "disclosure", "vote"),
                                   [*proposal["transactionIds"], vote["transactionId"]],
                                   [*proposal["transactions"], vote["transaction"]], strict=True):
            saved = lookup(args.db, stage, include_transaction=True)
            require(saved["txid"] == txid and same(saved["transaction"], tx)
                    and c.payment(tx)[0] == saved["outpoint"], "different signed fee reservation")
        slots = authenticated_slots(manifest, vote)
        before = observe()
        point = registered_point(before, manifest, enrollment)
        status = before["models"][c.CLASS]

        def inspect(peer):
            peer_id = peer.call("getInfo")["p2pId"]
            tip, report = c.selected_admission(peer)
            require(tip == point["tip"], "changed decision tip")
            check_receipt(point, status, report, proposal, vote)
            receipt = c.verify_vote_packets(args, peer, proposal, vote, tip, report)
            check_lineage(peer, point, before["history"]["pair"]["acceptedAt"], receipt)
            require(point["registrationDaa"] <= receipt["proposalDaa"] <= receipt["decisionDaa"] <= point["daa"]
                    and receipt["decisionBlock"] == report["model"]["latestDecision"]["block"]
                    and peer.call("getInfo")["p2pId"] == peer_id, "wrong decision branch or reader")
            return peer_id, receipt

        with ThreadPoolExecutor(4) as pool:
            views = list(pool.map(inspect, peers))
        receipt = views[0][1]
        require({p for p, _ in views} == {v["service"]["peer"] for v in point["services"].values()}
                and all(same(r, receipt) for _, r in views), "different decision readers or receipts")
        after = observe()
        require(same(point, registered_point(after, manifest, enrollment))
                and same(before["history"], after["history"]) and same(before["models"], after["models"]),
                "changed service or model during decision audit")
        return dict(receipt, matchingPeers=4, slots=slots, generation=proposal["generation"],
                    registrationBlock=point["registration"], votingDeadlineExclusive=proposal["deadlineExclusive"],
                    evidenceUntilExclusive=model_window(point["activation"], proposal["deadlineExclusive"]), authorized=status["authorized"],
                    stopped=status["stopped"], candidateMiningAuthorized=receipt["yes"] and receipt["miningAuthorized"],
                    modelViewSha256=status["modelViewSha256"], signingAuthorized=False, submissionAuthorized=False)
