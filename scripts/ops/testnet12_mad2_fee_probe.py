"""Read the original T12 enrollment and consent fee candidates on four local wRPC ports.

The address index, mempool and locks are separate reads bracketed by ledger
observations. They cannot establish spendability, ownership or a reservation.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import json

from smol_admission_carriers import (BINDING_INPUT, ENROLLMENT_INPUT, CONSENT_FEE_INPUT, CONSENT_INPUT_SOMPI, ROOTS, SCRIPT,
                                     check_coin_maturity, require, spendable, snapshot)
from testnet12_mad2_funding import uint
from testnet12_public_fence_preflight import selected_snapshot
from testnet12_public_fence_observe import WsRpc, observe, selected

# Deployed T12 profile only (identity checked by selected_snapshot).
MATURITY_DAA = 600
POINTS = {**ROOTS, CONSENT_FEE_INPUT: CONSENT_INPUT_SOMPI}


def read_peer(peer, *, after_binding=False):
    coins = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=list(POINTS)))
    fees = []
    for key in ((ENROLLMENT_INPUT,) if after_binding else ROOTS):
        tx, index = key.split(":")
        fees.append(dict(point=dict(transactionId=tx, index=int(index))))
    # These are the two values spendable verifies on the named producer facts response.
    # An old server cannot prove atomicity of its internal class and lock reads.
    sink, virtual = coins.get("sink"), coins.get("virtualDaa")
    require(coins.get("available") is True and uint(virtual), "missing acceptance read")
    indexed = spendable(peer, fees, (CONSENT_FEE_INPUT,), expected_sink=sink, expected_virtual_daa=virtual)
    return dict(coins=coins, spendableRead=indexed, status="observed",
                producerFactsPoint=dict(chainPoint=sink, daaScore=virtual))


def validate(row, cp, virtual, *, after_binding):
    parent = cp["parentDaa"]
    require(type(after_binding) is bool and uint(parent) and uint(cp["daa"])
            and uint(virtual) and parent <= cp["daa"] <= virtual, "invalid fee clock")
    reply, indexed = row["coins"], row["spendableRead"]
    coins = reply["outpoints"]
    point = row.get("producerFactsPoint")
    require(isinstance(point, dict) and point.get("chainPoint") == cp["block"]
            and uint(point.get("daaScore")) and point["daaScore"] == virtual, "producer facts checkpoint mismatch")
    expected = POINTS.keys() - {BINDING_INPUT} if after_binding else POINTS.keys()
    require(row["status"] == "observed" and reply["available"] is True and reply["sink"] == cp["block"]
            and uint(reply["virtualDaa"]) and reply["virtualDaa"] == virtual and reply["reserveBalances"] == []
            and isinstance(coins, list) and [c["outpoint"] for c in coins] == list(POINTS)
            and isinstance(indexed, dict) and indexed.keys() == expected, "incomplete fee view")
    rows = []
    for coin in coins:
        key = coin["outpoint"]
        if after_binding and key == BINDING_INPUT:
            require(coin["present"] is False, "binding input reappeared")
            continue
        entry = indexed[key]
        require(coin["present"] is True and uint(coin["amount"]) and uint(entry["amount"])
                and coin["amount"] == entry["amount"] == POINTS[key]
                and uint(coin["scriptVersion"], 16) and isinstance(coin["scriptHex"], str)
                and format(coin["scriptVersion"], "04x") + coin["scriptHex"] == entry["scriptPublicKey"] == SCRIPT
                and uint(coin["blockDaaScore"]) and coin["blockDaaScore"] == entry["blockDaaScore"]
                and coin["isCoinbase"] is entry["isCoinbase"], "fee candidate mismatch")
        check_coin_maturity(entry, parent, MATURITY_DAA)
        role = "enrollment" if after_binding else "registration_candidate"
        rows.append(dict(outpoint=key, role="consent" if key == CONSENT_FEE_INPUT else role,
                         amountSompi=coin["amount"], coinbase=coin["isCoinbase"], blockDaa=coin["blockDaaScore"],
                         ageAtParent=parent-coin["blockDaaScore"]))
    return rows


def check_inputs(rpc, cp, virtual, maturity):
    """Recheck the two remaining grants at the signed tip. Never accept the spent binding grant."""
    require(uint(maturity) and maturity == MATURITY_DAA, "different coinbase maturity")
    row = read_peer(rpc, after_binding=True)
    validate(row, cp, virtual, after_binding=True)
    require(snapshot(rpc, cp["parent"], cp["palwCommitment"], include_fee_clock=True)
            == (cp["parentDaa"], cp["block"], virtual), "first fee point moved")
    return row["spendableRead"]


def check_tip_fees(rpc, tip, virtual):
    cp = selected(rpc, tip)
    cp["parentDaa"] = selected(rpc, cp["parent"])["daa"]
    return check_inputs(rpc, cp, virtual, MATURITY_DAA)


def review(before, readings, after, *, after_binding=False):
    start, peers, scores = selected_snapshot(before)
    end, final_peers, final_scores = selected_snapshot(after)
    cp = before["checkpoint"]
    parent = cp["parentDaa"]
    require(start <= end and peers == final_peers and scores == final_scores and len(set(scores.values())) == 1
            and cp == after["checkpoint"] and uint(after["checkpoint"]["parentDaa"])
            and uint(parent) and parent <= cp["daa"], "fee checkpoint changed or invalid")
    require(isinstance(readings, list) and len(readings) == 4 and len({
        json.dumps(row, sort_keys=True, allow_nan=False) for row in readings}) == 1, "fee views disagree")
    row = readings[0]
    virtual = next(iter(scores.values()))
    rows = validate(row, cp, virtual, after_binding=after_binding)
    return dict(diagnosticOnly=True, observedFrom=before["observedAt"], observedUntil=after["observedAt"],
                checkpoint=cp, virtualDaa=virtual, producerFactsPoint=row["producerFactsPoint"],
                peers=len(peers), coinbaseSpendMaturityDaa=MATURITY_DAA,
                observedCandidates=rows, registrationInputSelected=False, spendabilityProven=False,
                reservationMadeByProbe=False, enrollmentEligibilityProven=False)


def collect(peers, *, after_binding=False):
    with ThreadPoolExecutor(4) as pool:
        block = peers[0].call("getBlockDagInfo")["sink"]
        def checkpoint():
            return observe(peers, block, map_peers=pool.map, include_parent_daa=True, include_selected_daa=True)
        before = checkpoint()
        readings = list(pool.map(lambda peer: read_peer(peer, after_binding=after_binding), peers))
        return review(before, readings, checkpoint(), after_binding=after_binding)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ports", required=True, type=int, nargs=4)
    parser.add_argument("--after-binding", action="store_true", help="Require the binding input absent and both first grants present")
    args = parser.parse_args()
    with ExitStack() as stack:
        clients = [stack.enter_context(closing(WsRpc(port=port, timeout=120))) for port in args.ports]
        print(json.dumps(collect(clients, after_binding=args.after_binding), sort_keys=True, allow_nan=False, indent=2))
