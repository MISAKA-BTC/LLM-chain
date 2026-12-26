"""Read the public v3 Holder's initial payer inputs on four pinned nodes.

This checks starting outpoints before the first run. A spent input on a
restart needs native change/journal reconciliation, never a new mandate.
"""
from concurrent.futures import ThreadPoolExecutor
from math import isqrt

from testnet12_mad2_handoff import same
from testnet12_paid_producer import _pin
from testnet12_public_fence_observe import registrant_address
from testnet12_public_fence_preflight import digest64, require, uint
from testnet12_registrant_observation import MATURITY_DAA, digest, index


# Public T12 stock 69-byte ML-DSA P2PKH, one input, change to the same
# script. Both pluralities are two. See calc_storage_mass in core/src/mass
# and the production relay settings in mining/src/{manager,mempool/config}.
TESTNET12_BLOCK_MASS = 500_000
_SCALE = 4 * 1_000_000_000_000
MIN_CHANGE = (8 + 2 + 8 + 69 + 7310) * 30


def change_storage_mass(amount, fee):
    require(uint(amount) and uint(fee) and 0 < fee < amount, "invalid single-input change")
    return _SCALE // (amount - fee) - _SCALE // amount


def carrier_room(amount, fee):
    return (uint(amount) and uint(fee) and fee > 0 and amount >= fee + MIN_CHANGE
            and change_storage_mass(amount, fee) <= TESTNET12_BLOCK_MASS)


def offer_minimum(fee):
    """Sufficient continuous interval for matching at the full fee cap.

    Bound the difference of floors by ceil(C*fee / (amount*(amount-fee))).
    The exact integer difference can oscillate at a boundary. Do not use
    binary search on it or call this conservative floor a consensus rule.
    """
    require(uint(fee) and fee > 0, "invalid fee cap")
    need = (_SCALE * fee + TESTNET12_BLOCK_MASS - 1) // TESTNET12_BLOCK_MASS
    n = (fee + isqrt(fee * fee + 4 * need)) // 2
    minimum = max(fee + MIN_CHANGE, n + int(n * (n - fee) < need))
    require(uint(minimum), "no representable input at cap")
    return minimum


def _check_inputs(peer, cp, payers):
    locks = peer.call("getPalwProducerFacts", dict(classId="", bondTransactionId="", bondIndex=0, withBond=False))
    require(locks["available"] is True and locks["chainPoint"] == cp["block"]
            and same(locks["daaScore"], cp["virtualDaa"]), "changed payer lock point")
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


def _starting_room(rows, groups, authorities):
    """A necessary condition for a fresh ordinary action, before a native packet quote."""
    amounts = {key: amount for key, _, amount, _, _ in rows}
    result = []
    for (_, points), authority in zip(groups, authorities, strict=True):
        # reconcile() appends named fee inputs after the ordinary policy
        # sources. These dedicated inputs cannot fund a new v3 ROLE action.
        count = authority["policySourceCount"]
        floor = authority["minimumCarrierFeeSompi"]
        limit = authority["maximumReservedInputSompi"]
        require(0 < count <= len(points) and len(points) == count + authority["namedFeeInputCount"]
                and 0 < floor <= authority["maximumFeePerAction"], "invalid Holder funding scope")
        eligible = [amounts[key] for key in points[:count] if amounts[key] <= limit and carrier_room(amounts[key], floor)]
        require(eligible, "no ordinary Holder input covers the carrier floor and positive change within storage, dust and reservation limits")
        # Current inputs only. A future election needs a new native quote
        # and selected change/journal reconciliation at that parent.
        result.append(dict(bond=authority["bond"], inputsAboveFeeFloorWithinLimit=len(eligible),
                           inputsAboveKeyEstimateWithinLimit=sum(carrier_room(v, authority["keyBindingEstimateSompi"]) for v in eligible)))
    return result


def opening_inputs():
    """Pinned first recovery and KEY02 fee outputs. These need not be ROLE payers."""
    from testnet12_tb1_holder_review import owner_for, TUNNEL_BONDS
    from testnet12_tb1_initial_review import sources

    _, roster, fees, owners = sources()
    seats = {"bond-"+str(i): i for i in TUNNEL_BONDS}
    seats["recovery"] = 0
    plan = {}
    for row in fees["transactions"]:
        bond = seats.pop(row["stage"])
        payer = owner_for(roster, owners, bond)["ownerAddressPayload"]
        amount, cap, daa = row["amountSompi"], row["feeCapSompi"], row["confirmedDaa"]
        require(digest64(payer) and uint(amount) and uint(cap) and uint(daa)
                and 0 < cap < amount < 2**64 and row["outpoint"] not in plan,
                "invalid opening fee or missing positive change")
        plan[row["outpoint"]] = (payer, amount, daa)
    require(not seats and len(plan) == 5, "incomplete initial funding")
    return plan


def verify_opening(rows, plan):
    observed = {key: (payer, amount, daa) for key, payer, amount, daa, _ in rows if key in plan}
    require(len(plan) == 5 and same(observed, plan), "changed initial funding at Holder parent")


def observe(clients, expected, identity, groups, *, authorities=None, include_opening=False):
    """groups are (payer address payload, original outpoints) from the inspected policies."""
    require(len(clients) == len(expected) == len(groups) == 4 and len({p["peer"] for p in expected}) == 4,
            "need four distinct public Holder observations")
    payers, seen = {}, set()
    for payer, points in groups:
        require(digest64(payer) and points and seen.isdisjoint(points) and len(set(points)) == len(points),
                "missing or repeated Holder funding")
        seen.update(points)
        payers.setdefault(payer, []).extend(points)

    # Inspect opening and ordinary sources under the *same* pins. Do not
    # count initial change as available money for future ROLE packets.
    plan = opening_inputs() if include_opening else {}
    require(seen.isdisjoint(plan), "initial funding reused for ordinary fees")
    for key, (payer, _, _) in plan.items():
        payers.setdefault(payer, []).append(key)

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
    if include_opening:
        verify_opening(rows, plan)
    return dict(point=cp, virtualParents=parents, observations=4, outpoints=len(rows),
                openingInputsVerified=include_opening, openingOutpoints=len(plan), ordinaryAndNamedOutpoints=len(seen),
                inputSha256=digest(rows), amountSompi=sum(row[2] for row in rows),
                selectedSourcesVerified=True, journalReservationsVerified=False,
                startingFeeRoom=None if authorities is None else _starting_room(rows, groups, authorities),
                recurringFeeQuoteSompi=None, signingAuthorized=False, paymentAuthorized=False)
