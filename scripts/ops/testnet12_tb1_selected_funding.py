"""Read the public v3 Holder's initial payer inputs on four pinned nodes.

This checks starting outpoints before the first run. A spent input on a
restart needs native change/journal reconciliation, never a new mandate.
"""
from concurrent.futures import ThreadPoolExecutor

from testnet12_mad2_handoff import same
from testnet12_paid_producer import _pin
from testnet12_public_fence_observe import registrant_address
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_registrant_observation import MATURITY_DAA, digest, index


def _check_inputs(peer, cp, payers):
    locks = peer.call("getPalwProducerFacts", dict(classId="", bondTransactionId="", bondIndex=0, withBond=False))
    require(locks["available"] is True and locks["chainPoint"] == cp["block"], "changed payer lock point")
    locked = set(locks["lockedBondOutpoints"])
    rows = []
    for payer, points in sorted(payers.items()):
        address = registrant_address(bytes.fromhex(payer))
        script = "000076c440"+payer+"88a6"
        listed, spent = index(peer, address, script)
        for offset in range(0, len(points), 64):
            batch = points[offset:offset+64]
            reply = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=batch))
            require(reply["available"] is True and reply["sink"] == cp["block"]
                    and same(reply["virtualDaa"], cp["virtualDaa"]) and reply["reserveBalances"] == []
                    and [row["outpoint"] for row in reply["outpoints"]] == batch, "changed Holder payer view")
            for coin in reply["outpoints"]:
                key = coin["outpoint"]
                require(key not in locked and key not in spent and key in listed and coin["present"] is True,
                        "missing, locked or pending Holder source")
                item = listed[key]
                require(uint(coin["amount"]) and 0 < coin["amount"] < 2**64 and coin["amount"] == item["amount"]
                        and uint(coin["blockDaaScore"]) and coin["blockDaaScore"] == item["blockDaaScore"] <= cp["virtualDaa"]
                        and coin["isCoinbase"] is item["isCoinbase"]
                        and (not coin["isCoinbase"] or coin["blockDaaScore"]+MATURITY_DAA <= cp["virtualDaa"])
                        and same(coin["scriptVersion"], 0) and "0000"+coin["scriptHex"] == script,
                        "wrong payer, amount or maturity")
                require(peer.call("getStakeBond", dict(bondOutpoint=key))["available"] is False,
                        "Holder source is staked")
                rows.append((key, payer, coin["amount"], coin["blockDaaScore"], coin["isCoinbase"]))
        again, pending = index(peer, address, script)
        require(all(same(again.get(k), listed[k]) and k not in pending for k in points),
                "Holder source changed during inspection")
    return rows


def observe(clients, expected, identity, groups):
    """groups are (payer address payload, original outpoints) from the inspected policies."""
    require(len(clients) == len(expected) == len(groups) == 4 and len({p["peer"] for p in expected}) == 4,
            "need four distinct public Holder observations")
    payers, seen = {}, set()
    for payer, points in groups:
        require(digest64(payer) and points and seen.isdisjoint(points) and len(set(points)) == len(points),
                "missing or repeated Holder funding")
        seen.update(points)
        payers.setdefault(payer, []).extend(points)

    def read(peer, pin):
        who, cp, parents = _pin(peer, identity)
        require(same(who, pin), "Holder reader differs from inventory")
        return cp, parents, _check_inputs(peer, cp, payers)

    def confirm(peer, pin, snapshot):
        require(same(_pin(peer, identity), (pin, *snapshot[:2])), "Holder observation changed")

    with ThreadPoolExecutor(4) as pool:
        readings = list(pool.map(read, clients, expected))
        list(pool.map(confirm, clients, expected, readings))
    require(all(same(readings[0], row) for row in readings), "different selected Holder inputs")
    cp, parents, rows = readings[0]
    return dict(point=cp, virtualParents=parents, observations=4, outpoints=len(rows),
                inputSha256=digest(rows), amountSompi=sum(row[2] for row in rows),
                selectedSourcesVerified=True, journalReservationsVerified=False,
                recurringFeeQuoteSompi=None, signingAuthorized=False, paymentAuthorized=False)
