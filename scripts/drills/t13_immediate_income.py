"""Read the original Minimal v2 BFT allocation without requiring a later market fill."""
from paid_devnet_resume import read_committed_court_rows
from t13_market_rewards import amount, hash64, issued_legs, require, resident, selected
from testnet12_tb1_award_accounting import check_debit
from testnet12_tb1_service_payments import bft_plan


def original_plan(peer, award, allocation, payment, origin_root):
    # Each header carries its parent's state. The payment need not be the first
    # child: an older queue may keep this credit pending across several blocks.
    block = allocation["block"]
    if payment["parent"] == block:
        child = payment
    else:
        page = peer.call("getVirtualChainFromBlock", dict(startHash=block, includeAcceptedTransactionIds=False,
                                                        minConfirmationCount=None))
        added = page["addedChainBlockHashes"]
        require(not page["removedChainBlockHashes"] and added, "service allocation no longer selected")
        child = selected(peer, hash64(added[0]))
    require(child["parent"] == block and allocation["blue"] < child["blue"] <= payment["blue"]
            and allocation["daa"] <= child["daa"] <= payment["daa"]
            and child["palwCommitment"] == origin_root, "different service allocation child or root")

    def rows(point):
        return read_committed_court_rows(peer, dict(block=point["block"], parentStateRoot=point["palwCommitment"]))

    before, after = rows(allocation), rows(child)
    binding = b'BMR1/QF1/1/\x0f' + bytes.fromhex(award["claim"])
    require(binding not in before, "service period already bound before the award")
    return dict(bft_plan(award, before, after), acceptingChild=child)


def validate(peer, row, award, state, model, recipient, allocation, payment):
    """Match the worker's one contribution to the earned leg, never the payer refund."""
    require(not any(k in award for k in ("deferredCustody", "deferredAward", "currentCustodyOutput",
                                         "workerForfeiture", "fundingEvidence")),
            "mixed immediate and deferred service evidence")
    receipt, funding, service = (award[k] for k in ("receipt", "fundingOutput", "serviceFunding"))
    legs = issued_legs(state, award, model)
    claim = hash64(row["claim"])
    confirmation = state["retainedSourceConfirmation"]
    require(state["claim"] == award["claim"] == claim and state["original"]["model"] == model == row["class"]
            and hash64(row["work"]) == receipt["work"] and hash64(row["reservation"]) == receipt["reservation"]
            and row["recipient"] == hash64(recipient) and row["awardBlock"] == receipt["block"]
            == row["allocationBlock"] == allocation["block"]
            and allocation["daa"] == amount(row["allocationDaa"]) == amount(confirmation["issuanceDaa"])
            and hash64(confirmation["parentRoot"]) == allocation["palwCommitment"]
            and hash64(confirmation["profile"]) == hash64(row["protocolProfile"])
            and allocation["parent"] == hash64(receipt["source"]), "wrong immediate source or issuance")
    slot = receipt["consumedExecSlot"]
    require(slot and slot["claim"] == claim and slot["reservation"] == row["reservation"]
            and receipt["bftPaid"] is True and receipt["serviceDisposition"] == "allocatedToPayout"
            and amount(receipt["bftHeldSompi"]) == 0 and legs["bft"] > 0, "held or unconsumed BFT income")
    require(funding["sourcePolicy"] == "market-expiry-burn-v2"
            and amount(funding["outputSompi"]) >= legs["issued"]
            and funding["transactionId"] == hash64(row["fundingTransactionId"]) != hash64(row["transactionId"])
            and funding["index"] == row["fundingIndex"] and type(row["fundingIndex"]) is int
            and service and service["applied"] is True and service["awardBlock"] == allocation["block"],
            "wrong immediate funding or pending service debit")
    source = selected(peer, receipt["source"])
    require(source["daa"] == amount(funding["sourceDaa"]) <= allocation["daa"]
            and source["blue"] < allocation["blue"], "different original service period source")
    coin = funding["transactionId"], funding["index"], amount(funding["outputSompi"])
    change = check_debit(coin, service, "service", legs["refund"] + legs["bft"], claim)
    require(change and change[2] >= legs["lp"] + legs["purchase"] and change[0] != row["transactionId"],
            "missing or misclassified market remainder")
    plan = original_plan(peer, award, allocation, payment, hash64(row["allocationRoot"]))
    owned = sum(seat["sompi"] for seat in plan["bft"] if seat["payload"] == recipient)
    require(0 < owned == amount(row["serviceSompi"]), "not the recipient's exact earned BFT share")
    # Only immutable identities survive between the unspent and spent reads.
    return dict(kind="immediate-bft-v2", claim=resident.claim_identity(state), source=source,
                awardBlock=receipt["block"], issuance=state["actualIssuance"], service=service, funding=funding,
                authority=hash64(receipt["bftAuthority"]), plan=plan, earnedSompi=str(owned),
                reimbursementSompi=str(legs["refund"]))
