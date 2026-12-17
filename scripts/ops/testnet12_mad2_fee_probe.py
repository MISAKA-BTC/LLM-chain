"""Read the original T12 enrollment and consent fee candidates on four local wRPC ports.

The address index, mempool and locks are separate reads bracketed by ledger
observations. They cannot establish spendability, ownership or a reservation.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import json

from smol_admission_carriers import (CONSENT_FEE_INPUT, CONSENT_INPUT_SOMPI, ROOTS, SCRIPT,
                                     check_coin_maturity, require, spendable)
from testnet12_mad2_funding import uint
from testnet12_public_fence_preflight import selected_snapshot
from testnet12_public_fence_observe import WsRpc, observe

# Deployed T12 profile only (identity checked by selected_snapshot).
MATURITY_DAA = 600
POINTS = {**ROOTS, CONSENT_FEE_INPUT: CONSENT_INPUT_SOMPI}


def read_peer(peer):
    coins = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=list(POINTS)))
    fees = []
    for key in ROOTS:
        tx, index = key.split(":")
        fees.append(dict(point=dict(transactionId=tx, index=int(index))))
    # These are the two values spendable verifies on the named producer facts response.
    # An old server cannot prove atomicity of its internal class and lock reads.
    sink, virtual = coins.get("sink"), coins.get("virtualDaa")
    require(coins.get("available") is True and uint(virtual), "missing acceptance read")
    indexed = spendable(peer, fees, (CONSENT_FEE_INPUT,), expected_sink=sink, expected_virtual_daa=virtual)
    return dict(coins=coins, spendableRead=indexed, status="observed",
                producerFactsPoint=dict(chainPoint=sink, daaScore=virtual))


def review(before, readings, after):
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
    reply, indexed = row["coins"], row["spendableRead"]
    coins = reply["outpoints"]
    virtual = next(iter(scores.values()))
    point = row.get("producerFactsPoint")
    require(isinstance(point, dict) and point.get("chainPoint") == cp["block"]
            and uint(point.get("daaScore")) and point["daaScore"] == virtual, "producer facts checkpoint mismatch")
    require(row["status"] == "observed" and reply["available"] is True and reply["sink"] == cp["block"]
            and uint(reply["virtualDaa"]) and reply["virtualDaa"] == virtual and reply["reserveBalances"] == []
            and isinstance(coins, list) and [c["outpoint"] for c in coins] == list(POINTS)
            and isinstance(indexed, dict) and indexed.keys() == POINTS.keys(), "incomplete fee view")
    rows = []
    for coin in coins:
        key = coin["outpoint"]
        entry = indexed[key]
        require(coin["present"] is True and uint(coin["amount"]) and uint(entry["amount"])
                and coin["amount"] == entry["amount"] == POINTS[key]
                and uint(coin["scriptVersion"], 16) and isinstance(coin["scriptHex"], str)
                and format(coin["scriptVersion"], "04x") + coin["scriptHex"] == entry["scriptPublicKey"] == SCRIPT
                and uint(coin["blockDaaScore"]) and coin["blockDaaScore"] == entry["blockDaaScore"]
                and coin["isCoinbase"] is entry["isCoinbase"], "fee candidate mismatch")
        check_coin_maturity(entry, parent, MATURITY_DAA)
        rows.append(dict(outpoint=key, role="consent" if key == CONSENT_FEE_INPUT else "registration_candidate",
                         amountSompi=coin["amount"], coinbase=coin["isCoinbase"], blockDaa=coin["blockDaaScore"],
                         ageAtParent=parent-coin["blockDaaScore"]))
    return dict(diagnosticOnly=True, observedFrom=before["observedAt"], observedUntil=after["observedAt"],
                checkpoint=cp, virtualDaa=virtual, producerFactsPoint=point, peers=len(peers), coinbaseSpendMaturityDaa=MATURITY_DAA,
                observedCandidates=rows, registrationInputSelected=False, spendabilityProven=False,
                reservationMadeByProbe=False, enrollmentEligibilityProven=False)


def collect(peers):
    with ThreadPoolExecutor(4) as pool:
        block = peers[0].call("getBlockDagInfo")["sink"]
        def checkpoint():
            return observe(peers, block, map_peers=pool.map, include_parent_daa=True, include_selected_daa=True)
        before = checkpoint()
        readings = list(pool.map(read_peer, peers))
        return review(before, readings, checkpoint())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ports", required=True, type=int, nargs=4)
    args = parser.parse_args()
    with ExitStack() as stack:
        clients = [stack.enter_context(closing(WsRpc(port=port, timeout=120))) for port in args.ports]
        print(json.dumps(collect(clients), sort_keys=True, allow_nan=False, indent=2))
