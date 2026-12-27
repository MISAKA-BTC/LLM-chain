"""Witness one service payout or minimal-v2 expense reimbursement on four or eight local archival nodes.

Observe the actual unspent output, then recheck the selected payment and the
later accepted Job. Expense recovery is distinct from investment income.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path
import re
import struct
import sys

from t13_market_rewards import (BASE, CLAIM, PaidPeerRpc, amount, hash64, local_fleet, pin, read_file, read_status,
                                require, resident, selected)
from testnet_rfc_qualification import check_issuance
from protected_claim_observation import unsigned
from testnet12_tb1_service_payments import coinbase_policy
import t13_income_authority as authority

VIEW = "minimal-resident-refund-v1"
SERVICE = "resident-service-income-v2"
SINGLE = "resident-service-income-v1"
SCHEMA = "t13-direct-payment-v1"


class AwaitingIncome(ValueError):
    """A checked native view has no live service income for this subject yet."""


def income_age(peers, fleet, credit, *, previous=None, reservation=None):
    """Check the worker's no-anchor rule against the accepting child, not the carrier."""
    cp, nodes = fleet["checkpoint"], fleet["nodes"]

    def read(pair):
        peer, node = pair
        # The schedule uses raw virtual DAA, unlike the award status view.
        point = dict(virtual=node["virtualDaa"], daa=cp["daa"])
        return coinbase_policy(peer, point, cp["genesis"])

    with ThreadPoolExecutor(max_workers=len(peers)) as pool:
        policies = list(pool.map(read, zip(peers, nodes, strict=True)))
    policy = policies[0]
    require(all(p == policy for p in policies), "different coinbase age policies")
    accepted = unsigned(credit["daa"])
    eligible = unsigned(accepted + policy["withoutAnchorDaa"])
    age = dict(policy=policy, acceptingBlock=hash64(credit["block"]), acceptedDaa=accepted, eligibleDaa=eligible)
    if previous is not None:
        require(resident.canonical(previous.get("coinbaseAge")) == resident.canonical(age),
                "missing or changed coinbase age evidence")
    if reservation is not None:
        require(unsigned(reservation) >= eligible, "reservation before service coinbase maturity")
    elif previous is None:
        require(all(node["virtualDaa"] >= eligible for node in nodes), "unspent service coinbase is immature")
    return age


def journal_match(path, offer, spend):
    require(re.fullmatch(r"resident-job-[a-f0-9]{128}-(0|[1-9][0-9]{0,19})\.signed", path.name),
            "expected public resident Job packet")
    receipt, payload = resident.read_file(path.absolute(), 1 << 20, spend["payloadSha256"], True)
    size = resident.integer(offer["signingMessageBytes"], 1, 1 << 20)
    require(size < len(payload) == spend["payloadBytes"] and
            hashlib.sha256(payload[:size]).hexdigest() == offer["signingMessageSha256"],
            "accepted packet does not match the native Job message")
    return dict(file=path.name, bytes=len(payload), sha256=receipt["sha256"],
                device=receipt["device"], inode=receipt["inode"])


def validate_origin(row, state, model):
    claim = hash64(row["claim"])
    check_issuance(state, claim)
    issuance = state["actualIssuance"]
    quote = issuance["quote"]
    c = amount(state["nominalReward"]["rewardSompi"])
    paid = amount(state["feeFinalization"]["paidServiceSompi"])
    refund = min(c // 20, paid)
    require(state["claim"] == claim and row["class"] == model == state["offer"]["class"] == state["original"]["model"]
            and hash64(row["work"]) == issuance["work"] and hash64(row["allocationBlock"]) == issuance["block"]
            and hash64(row["reservation"]) == issuance["reservation"] and hash64(row["offer"]) == state["offer"]["id"]
            and hash64(row["feeFinalization"]) == state["feeFinalization"]["id"]
            and hash64(row["payer"]) == state["offer"]["feePayer"], "reimbursement has a different source")
    expected = dict(version=2, offer=row["offer"], claim=claim, payer=row["payer"], fee_finalization=row["feeFinalization"],
                    nominal_sompi=c, panel_budget_sompi=c//20, paid_service_sompi=paid, reimbursement_sompi=refund,
                    unissued_sompi=c//20-refund, issued_sompi=c-c//20+refund)
    require(resident.canonical(quote) == resident.canonical(expected) and 0 < refund == amount(row["reimbursementSompi"]),
            "unpaid or incorrect reimbursement")
    for field in ("fundingTransactionId", "transactionId", "allocationRoot", "paymentBlock"):
        hash64(row[field])
    for field in ("fundingIndex", "index"):
        require(type(row[field]) is int and 0 <= row[field] < 2**32, "bad payment outpoint")
    require(row["transactionId"] != row["fundingTransactionId"], "award source confused with actual payment")


def validate_service(row, award, model, recipient):
    receipt = award["receipt"]
    custody = award["deferredCustody"]
    service = custody["serviceDebit"]
    funding = custody["originalFunding"]
    require(award["fundingEvidence"] == "authenticatedDeferredCustody" and award["workerForfeiture"] is None
            and hash64(row["claim"]) == award["claim"] == custody["claim"]
            and hash64(row["awardBlock"]) == receipt["block"] == custody["awardBlock"]
            and hash64(row["work"]) == receipt["work"] and receipt["workConsumed"] is True
            and hash64(row["reservation"]) == receipt["reservation"]
            and row["class"] == receipt["model"] == model and row["recipient"] == recipient,
            "different service income owner")
    require(service["applied"] is True and 0 < amount(row["serviceSompi"]) <= amount(service["amountSompi"])
            and custody["maturity"] == service["point"] == dict(block=hash64(row["allocationBlock"]), daa=row["allocationDaa"])
            and amount(row["allocationDaa"]) <= amount(row["paymentDaa"])
            and funding["transactionId"] == hash64(row["fundingTransactionId"]) != hash64(row["transactionId"])
            and type(funding["index"]) is int and funding["index"] == row["fundingIndex"], "service income lacks the exact mature debit")
    for key in ("incomeId", "protocolProfile", "allocationRoot", "paymentBlock"):
        hash64(row[key])
    for key in ("index", "fundingIndex"):
        require(type(row[key]) is int and 0 <= row[key] < 2**32, "bad service outpoint")
    resident.hash32(row["incomeJournalSha256"])
    # The market may finish after the service debit. Only compare immutable rows.
    return dict(awardBlock=receipt["block"], maturity=custody["maturity"], service=service, funding=funding)


def service_output(row, genesis, *, legacy=False):
    """Rebuild NativeServiceIncomeV1 in Borsh field order, including all co-credits."""
    def raw(value):
        return bytes.fromhex(hash64(value))

    def point(tx, index):
        require(type(index) is int and 0 <= index < 2**32, "invalid income outpoint")
        return raw(tx) + struct.pack("<I", index)

    keys = ("claim", "work", "awardBlock", "serviceSompi", "fundingTransactionId", "fundingIndex")
    subject = {key: row[key] for key in keys}
    if legacy:
        require(all(k not in row for k in ("contributions", "outputSompi", "sourceLive")), "mixed income versions")
        items, total = [subject], amount(row["serviceSompi"])
    else:
        items, total = row["contributions"], amount(row["outputSompi"])
        require(row["sourceLive"] is (row["directSpend"] is None), "wrong income disposition")
    require(type(items) is list and 1 <= len(items) <= 64 and total > 0, "invalid income bundle size or amount")
    recipient, allocation = raw(row["recipient"]), raw(row["allocationBlock"])
    allocated, credit = amount(row["allocationDaa"]), amount(row["paymentUtxoDaa"])
    require(allocated <= amount(row["paymentDaa"]) <= credit
            and len({row["allocationBlock"], row["paymentBlock"], hash64(row["paymentAcceptingBlock"])}) == 3,
            "invalid income history")
    body = bytearray(raw(genesis) + recipient + allocation + raw(row["allocationRoot"]) + raw(row["paymentBlock"])
                     + point(row["transactionId"], row["index"]) + struct.pack("<QQI", total, credit, len(items)))
    last, works, inputs, paid = "", set(), set(), 0
    for item in items:
        require(type(item) is dict and item.keys() == subject.keys(), "unexpected service contribution")
        claim, work = hash64(item["claim"]), raw(item["work"])
        funding = point(item["fundingTransactionId"], item["fundingIndex"])
        share = amount(item["serviceSompi"])
        require(claim > last and work not in works and funding not in inputs and share > 0
                and item["fundingTransactionId"] != row["transactionId"], "duplicate, unordered or invalid service contribution")
        last = claim
        works.add(work)
        inputs.add(funding)
        paid += share
        body.extend(raw(claim) + work + raw(row["protocolProfile"]) + raw(item["awardBlock"]) + funding
                    + allocation + struct.pack("<Q", allocated) + recipient + struct.pack("<Q", share))
    require(paid == total and any(resident.canonical(item) == resident.canonical(subject) for item in items),
            "payment does not partition the named service income")
    require(hashlib.sha3_512(b"MISAKA/autonomous/native-service-income/v1" + body).hexdigest() == hash64(row["incomeId"])
            and hashlib.sha256(body).hexdigest() == row["incomeJournalSha256"], "native income receipt differs")
    return total


def match_income_journal(packet, journal, receipt):
    require(journal and re.fullmatch(r"autonomous-income-[a-f0-9]{128}-(0|[1-9][0-9]{0,9})", journal.name),
            "public worker income receipt required")
    require(journal.parent.samefile(packet.parent), "Job and income journals in different custody directories")
    match = resident.read_file(journal.absolute(), 64 << 10, receipt["incomeJournalSha256"])
    return dict(file=journal.name, **{k: match[k] for k in ("bytes", "sha256", "device", "inode")})


def validate_spend(row, target, prior, total):
    spend = row["directSpend"]
    require(isinstance(spend, dict), "direct spend missing")
    unspent = dict(row, directSpend=None)
    if "sourceLive" in row:
        require(row["sourceLive"] is False and prior["sourceLive"] is True
                and type(spend["changeLive"]) is bool and type(spend["carrierIndex"]) is int
                and 0 < spend["carrierIndex"] < 2**32, "invalid historical service spend")
        unspent["sourceLive"] = True
    require(prior["directSpend"] is None and
            resident.canonical(unspent) == resident.canonical(prior),
            "direct spend missing or earlier payment changed")
    offer = spend["acceptedOffer"]
    require(offer["minimalReview"] is True and offer["version"] == 2 and offer["phase"]["kind"] in ("queued", "exec-bound")
            and hash64(spend["offer"]) == offer["id"] == target and target != row.get("offer")
            and hash64(spend["job"]) == offer["job"] and offer["class"] == row["class"]
            and hash64(spend["carrierBlock"]) == offer["accepted"]["block"]
            and hash64(spend["transactionId"]) != row["transactionId"]
            and type(spend["changeIndex"]) is int and spend["changeIndex"] == 0, "different successor Job")
    fee, change = amount(spend["feeSompi"]), amount(spend["changeSompi"])
    require(min(fee, change) > 0 and fee + change == total, "payment, Job fee and change differ")


def observe(peer, node, cp, network, model, claim, successor, previous, recipient, target):
    tip = cp["block"]

    def view(kind, key):
        reply = peer.call("getPalwFenceSchedule", dict(view=kind, key=f"{tip}/{key}"))
        doc = resident.checked_view(reply, kind, tip, {"network": network})
        require(amount(doc["selectedBlue"]) == cp["blue"] and amount(doc["selectedDaa"]) == cp["daa"]
                and amount(doc["importEpoch"]) == node["importEpoch"], "missing receipt or import generation changed")
        if not doc["found"] and kind == SERVICE and previous is None:
            raise AwaitingIncome("service income not yet observed")
        require(doc["found"], "missing receipt")
        return doc

    query = f"{claim}/{recipient}" if recipient else claim
    later = view(CLAIM, successor) if successor else None
    if later:
        target = hash64(later["state"]["offer"]["id"])
    # Continue archived single-event observations only on the same V1 view.
    legacy = bool(recipient and previous and "contributions" not in previous["observation"]["receipt"])
    kind = (SINGLE if legacy else SERVICE) if recipient else VIEW
    payment_view = view(kind, query if not target else f"{query}/job/{target}")
    row = payment_view["state"]
    require(row["claim"] == claim, "wrong payment Claim")
    root = payment_view["nativePostStateRoot"]

    def checked(subject, doc):
        require(doc["nativePostStateRoot"] == root, "post-state changed around reimbursement read")
        return resident.checked_claim(doc["state"], subject, amount(doc["rateClockAbsoluteMs"]))

    if recipient:
        point = dict(block=tip, nowDaa=max(node["virtualDaa"], min(cp["daa"] + 1, 2**64-1)))
        award = read_status(peer, "moe3-award", claim, "palwMoe3Award", point)
        require(award["root"] == root, "award post-state changed")
        allocation = selected(peer, hash64(row["allocationBlock"]))
        immediate = award.get("minimalReviewSettlement") is not None
        if immediate:
            import t13_immediate_income
            issued = checked(claim, view(CLAIM, claim))
            require(target != issued["offer"]["id"], "service income reused the issuing offer")
        else:
            origin = validate_service(row, award, model, recipient)
    else:
        original = checked(claim, view(CLAIM, claim))
        validate_origin(row, original, model)
        origin = resident.claim_identity(original)
        total = amount(row["reimbursementSompi"])
    payment = selected(peer, row["paymentBlock"])
    # A service payment can wait behind older queued payouts. The native
    # income reader authenticates its first drain. Refunds still pay immediately.
    if recipient:
        if immediate:
            origin = t13_immediate_income.validate(peer, row, award, issued, model, recipient, allocation, payment)
        require(allocation["daa"] == amount(row["allocationDaa"]) and allocation["blue"] < payment["blue"],
                "wrong selected allocation")
    else:
        require(payment["parent"] == row["allocationBlock"], "wrong payment child")
    require(payment["daa"] == amount(row["paymentDaa"])
            and payment["blue"] <= cp["blue"], "wrong payment child")
    # The payment is the coinbase carrier. Its selected child records the
    # UTXO height. Bind both even if the chain's DAA did not advance.
    credit = selected(peer, hash64(row.get("paymentAcceptingBlock")))
    require(credit["parent"] == payment["block"] and payment["blue"] < credit["blue"] <= cp["blue"]
            and credit["daa"] == amount(row.get("paymentUtxoDaa"))
            and payment["daa"] <= credit["daa"] <= cp["daa"], "wrong payment acceptance")
    result = dict(root=root, receipt=row, payment=payment, paymentAcceptance=credit, origin=origin)
    if recipient:
        total = service_output(row, network["genesis"], legacy=legacy)
        result["allocation"] = allocation
    if not target:
        require(row["directSpend"] is None, "unexpected spend during unspent observation")
        return result
    prior = previous["observation"]
    require(payment == prior["payment"] and credit == prior.get("paymentAcceptance")
            and result["origin"] == prior["origin"], "payment, acceptance or origin changed")
    earlier = selected(peer, previous["checkpoint"]["block"])
    require(all(earlier[k] == previous["checkpoint"][k] for k in earlier), "previous checkpoint changed")
    if recipient and not legacy:
        require(allocation == prior["allocation"], "selected allocation changed")
    validate_spend(row, target, prior["receipt"], total)
    spend = row["directSpend"]
    carrier = selected(peer, spend["carrierBlock"])
    accepted = selected(peer, hash64(spend["acceptingBlock"]))
    offer = spend["acceptedOffer"]
    if later:
        next_state = checked(successor, later)
        require(next_state["original"]["model"] == model and next_state["offer"] == offer,
                "successor Claim differs from charged Job")
        result["successor"] = resident.claim_identity(next_state)
    require(accepted["parent"] == carrier["block"] and carrier["daa"] == amount(offer["accepted"]["daa"])
            and carrier["blue"] == amount(offer["accepted"]["blue"])
            and accepted["daa"] == amount(spend.get("acceptingDaa"))
            and credit["daa"] <= earlier["daa"] <= carrier["daa"] <= accepted["daa"] <= cp["daa"]
            and credit["blue"] <= earlier["blue"] < carrier["blue"] < accepted["blue"] <= cp["blue"],
            "Job carrier or selected acceptance not after unspent observation")
    result.update(carrier=carrier, accepting=accepted)
    return result


def collect(peers, manifest, model, claim, activation, *, successor=None, previous=None, packet=None,
            recipient=None, income_journal=None, offer=None, custody=None, worker=None, expected_nodes=None):
    require(hash64(model) != BASE, "BASE is recovery-only")
    hash64(claim)
    if recipient is not None:
        hash64(recipient)
    require((custody is None) == (worker is None) and (custody is None or recipient is not None),
            "signed scope requires a service recipient, custody and worker policy")
    require(offer is None or successor is None, "provide one Job offer or successor Claim")
    target = offer if offer is not None else successor
    require((income_journal is not None) == (recipient is not None and target is not None),
            "income journal only required on service spend")
    if target is not None:
        require(hash64(target) != claim and packet is not None and previous is not None,
                "separate successor, signed journal and previous checkpoint required")
        require((previous.get("serviceAuthority") is not None) == (custody is not None),
                "signed scope changed between checkpoints")
    else:
        require(previous is None and packet is None, "unexpected previous checkpoint or journal")
    tip = hash64(peers[0].call("getBlockDagInfo")["sink"])
    first = pin(peers, tip, manifest)
    cp, nodes = first["checkpoint"], first["nodes"]
    ids = [{k: n[k] for k in ("peer", "importEpoch")} for n in nodes]
    require(expected_nodes is None or ids == expected_nodes, "observation peers or import generation changed")
    network = dict(genesis=cp["genesis"], params=cp["params"], schedule=cp["schedule"], minimalActivation=hash64(activation))
    run = dict(schema=SCHEMA, manifest=manifest["manifestSha256"], network=network, nodes=ids, model=model, claim=claim,
               source="earned_service" if recipient else "expense_refund", serviceRecipient=recipient)
    if previous is not None:
        require(all(previous[k] == v for k, v in run.items()) and previous["phase"] == "unspent",
                "prior run, model, source, profile or nodes differ")

    def read(pair):
        try:
            return observe(*pair, cp, network, model, claim, successor, previous, recipient, offer)
        except AwaitingIncome:
            # Consume the rest of the fleet before treating absence as retryable.
            # A pending first node must never hide a corrupt later reply.
            if previous is not None or recipient is None:
                raise
            return None

    with ThreadPoolExecutor(max_workers=len(peers)) as pool:
        rows = list(pool.map(read, zip(peers, nodes, strict=True)))
    if None in rows:
        after = pin(peers, tip, manifest)
        require(after["checkpoint"] == cp and after["nodes"] == nodes, "checkpoint changed during pending income read")
        require(all(row is None for row in rows), "partial service payment at a common checkpoint")
        raise AwaitingIncome("service payment not yet available across the fleet")
    require(len(rows) == len(peers) and all(resident.canonical(row) == resident.canonical(rows[0]) for row in rows[1:]),
            "payment or Job disagreement")
    event = rows[0]
    if custody is not None:
        scope = authority.preflight(custody, worker, network, event["receipt"])
        if not target:
            require(all(scope["notBefore"] <= node["virtualDaa"] < scope["expires"] for node in nodes),
                    "new Job outside signed authority window")
        else:
            require(income_journal.parent.samefile(custody)
                    and income_journal.name.startswith("autonomous-income-" + scope["payerPolicy"] + "-"),
                    "different payer policy or income directory")
        anchors = [authority.selected_anchor(peer, scope["fromBlock"], cp["genesis"], event["allocation"])
                   for peer in peers]
        require(all(a == anchors[0] for a in anchors), "different selected income authority anchors")
        run["serviceAuthority"] = scope
        run["coinbaseAge"] = income_age(peers, first, event["paymentAcceptance"], previous=previous)
        # admission_pin has already required a common virtual DAA across the fleet.
        observed = nodes[0]["virtualDaa"] if previous is None else unsigned(previous.get("unspentVirtualDaa"))
        require(scope["notBefore"] <= observed < scope["expires"] and observed >= run["coinbaseAge"]["eligibleDaa"]
                and (previous is None or observed >= previous["checkpoint"]["daa"]),
                "invalid recorded unspent clock")
        run["unspentVirtualDaa"] = observed
    if previous is not None:
        require(previous.get("serviceAuthority") == run.get("serviceAuthority"), "signed scope changed between checkpoints")
    journal = income = None
    if target:
        spend = event["receipt"]["directSpend"]
        journal = journal_match(packet, spend["acceptedOffer"], spend)
        if recipient:
            income = match_income_journal(packet, income_journal, event["receipt"])
    after = pin(peers, tip, manifest)
    require(after["checkpoint"] == cp and after["nodes"] == nodes, "tip, peer or import generation changed")
    return dict(run, phase="direct_job_fee" if target else "unspent", successorFinalChecked=successor is not None, checkpoint=cp, observation=event,
                journal=journal, incomeJournal=income, unattended="not_checked", profitReinvestment="not_checked", signingAuthority="not_checked")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--eight", action="store_true", help="require all eight isolated archival peers")
    parser.add_argument("model")
    parser.add_argument("claim")
    parser.add_argument("activation")
    parser.add_argument("output", type=Path)
    target = parser.add_mutually_exclusive_group()
    target.add_argument("--successor", help="later Claim ID for a completed Job")
    target.add_argument("--offer", help="accepted Job offer ID before its Claim or Final")
    parser.add_argument("--previous", type=Path)
    parser.add_argument("--previous-sha256")
    parser.add_argument("--packet", type=Path)
    parser.add_argument("--service-recipient", help="select actual earned income instead of reimbursement")
    parser.add_argument("--income-journal", type=Path)
    parser.add_argument("--service-custody", type=Path, help="verify signed payer and worker policies at both checkpoints")
    parser.add_argument("--worker-policy", help="expected fast-cycle worker policy ID")
    parser.add_argument("--follow-worker", metavar="PEER_ID",
                        help="resolve payment journals and verify the worker observation on every peer, inferring the offer if omitted")
    args = parser.parse_args()
    previous, digest = None, None
    if args.previous:
        previous, digest = read_file(args.previous)
        require(digest == args.previous_sha256, "prior evidence digest differs")
    else:
        require(args.previous_sha256 is None, "digest without previous evidence")
    manifest, _, ports = local_fleet(args.directory, eight=args.eight)
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(PaidPeerRpc("127.0.0.1", port, timeout=10))) for port in ports]
        if args.follow_worker is not None:
            from t13_reinvestment import follow
            require(previous and args.service_recipient and args.service_custody and args.worker_policy
                    and not args.packet and not args.income_journal,
                    "automatic follow needs a signed service checkpoint without manual journals")
            report = follow(peers, manifest, args.model, args.claim, args.activation,
                            previous=previous, digest=digest, directory=args.service_custody, worker=args.worker_policy,
                            peer_id=args.follow_worker, recipient=args.service_recipient, offer=args.offer, successor=args.successor)
        else:
            report = collect(peers, manifest, args.model, args.claim, args.activation,
                             successor=args.successor, offer=args.offer, previous=previous, packet=args.packet,
                             recipient=args.service_recipient, income_journal=args.income_journal,
                             custody=args.service_custody, worker=args.worker_policy)
    raw = resident.canonical(dict(report, previousSha256=digest)) + b"\n"
    with args.output.open("xb") as stream:
        stream.write(raw)
    print(json.dumps(dict(phase=report["phase"], source=report["source"], sha256=hashlib.sha256(raw).hexdigest(), unattended="not_checked")))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ImportError, ValueError, RuntimeError, KeyError, TypeError, AttributeError, IndexError) as exc:
        sys.exit(f"NOT VERIFIED: {exc}")
