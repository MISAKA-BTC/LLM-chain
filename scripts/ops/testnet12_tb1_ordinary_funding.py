"""Propose fresh ordinary v3 Holder inputs before signing any operation policy.

The caller supplies four authenticated read-only clients, their expected pins
and a trusted public profile, plus the exact selected point and sorted virtual
parents of its review. No CLI, private material, mempool submission or DB.

requests: one per reference seat, with seat, bond, payer (public payload),
feeCapSompi and inputLimitsSompi (one upper bound per requested initial UTXO).
The caller partitions its proposed remaining input budget into these limits.
Each selected coin must fit the stock T12 one-input change storage and
production dust limits at the proposed fee cap. The lower bound rounds up
conservatively. Other transaction shapes need an independent native quote.
pools: {payer: [{transactionId, index}, ...]} expressly offered for ordinary
fees. Sharing a pool never permits reusing an outpoint. excluded: outpoints
reserved for named fees, other workers, pending intents and any other holds.
An empty exclusion list is an explicit assertion, not a verified journal.
Every offered unprotected coin must pass four-node inspection; refresh stale
offers instead of quietly changing a reviewed selection.

Only a complete assignment returns an unsigned_resources-compatible worksheet.
Recheck at signature time, then run holder_authority.fleet against the actual
installed policies. A proposal neither reserves nor authorizes an input.
"""
from concurrent.futures import ThreadPoolExecutor
from copy import deepcopy
import heapq
import re

import testnet12_tb1_selected_funding as funding
import testnet12_tb1_unsigned_resources as resources
from smol_admission_carriers import point
from testnet12_mad2_handoff import same
from testnet12_public_fence_preflight import digest64, require, uint


def _points(entries):
    require(type(entries) is list, "expected explicit outpoint list")
    points = {}
    for item in entries:
        resources.tb.fields(item, "transactionId index")
        require(digest64(item["transactionId"]), "invalid transaction id")
        key = point(item)
        require(key not in points, "duplicate outpoint")
        points[key] = dict(item)
    return points


def _slots(requests, reference):
    roster = {s["seat"]: s["bond"] for s in reference["seats"]}
    require(type(requests) is list and len(requests) == len(roster) == 4, "expected four seats")
    slots = {}
    for item in requests:
        resources.tb.fields(item, "seat bond payer feeCapSompi inputLimitsSompi")
        seat, bond, payer = item["seat"], item["bond"], item["payer"]
        cap, limits = item["feeCapSompi"], item["inputLimitsSompi"]
        require(uint(seat) and uint(bond) and roster.pop(seat, None) == bond
                and digest64(payer), "unknown or repeated seat, bond or payer mismatch")
        # Conservative: retain positive change even at the full proposed cap.
        require(uint(cap) and cap >= reference["ordinaryKeyEstimateSompi"]
                and type(limits) is list and 0 < len(limits) <= 131072
                and all(uint(n) and n > cap for n in limits) and uint(sum(limits)),
                "invalid input budget or KEY02 fee cap")
        # A positive remainder alone can be dust or exceed an entire block.
        # Keep insufficient offers visible as unmatched slots.
        lower = funding.offer_minimum(cap) - 1
        slots.setdefault(payer, []).extend((lower, limit, seat, i) for i, limit in enumerate(limits))
    return slots


def _assign(slots, coins):
    """Maximum interval matching per payer, deterministic across RPC orderings.

    Process coins from smallest to largest, taking the eligible slot with
    the smallest upper limit. An exchange with any later coin preserves
    feasibility, including when several seats share a payer.
    """
    chosen = {}
    for payer, requests in slots.items():
        pending = iter(sorted(requests))
        slot = next(pending, None)
        eligible = []
        for amount, key in sorted(coins.get(payer, ())):
            while slot is not None and slot[0] < amount:
                _, limit, seat, index = slot
                heapq.heappush(eligible, (limit, seat, index))
                slot = next(pending, None)
            while eligible and eligible[0][0] < amount:
                heapq.heappop(eligible)
            if eligible:
                _, seat, index = heapq.heappop(eligible)
                chosen[seat, index] = (key, amount)
    return chosen



def confirm_unlocked(clients, expected, identity, cp, parents, points):
    """Local reservations can change while the same sink and virtual parents persist."""
    references = frozenset(points)
    require(len(clients) == len(expected) == 4 and len({w['peer'] for w in expected}) == 4
            and references and len(references) == len(points), "missing or duplicate fee references")
    def check(peer, pin):
        lock = peer.call("getPalwProducerFacts", dict(classId="", bondTransactionId="", bondIndex=0, withBond=False))
        require(lock["available"] is True and lock["chainPoint"] == cp["block"]
                and same(lock["daaScore"], cp["virtualDaa"])
                and type(lock["lockedBondOutpoints"]) is list
                and references.isdisjoint(lock["lockedBondOutpoints"]),
                "changed fee lock or reservation during inspection")
        require(same(funding._pin(peer, identity), (pin, cp, parents)), "changed selected point after lock read")
    with ThreadPoolExecutor(4) as pool:
        list(pool.map(check, clients, expected))


def _read(clients, expected, identity, cp, parents, payers):
    resources.tb.fields(identity, "genesis params schedule")
    require(identity["genesis"] == resources.tb.GENESIS
            and all(re.fullmatch("[0-9a-f]{64}", identity[k]) and int(identity[k], 16)
                    for k in ("params", "schedule")), "wrong public profile")
    require(len(clients) == len(expected) == 4 and len({p["peer"] for p in expected}) == 4,
            "need four distinct peers")

    def check(peer, pin):
        require(same(funding._pin(peer, identity), (pin, cp, parents)),
                "changed selected point, profile, peer or import")

    def read(peer, pin):
        check(peer, pin)
        return funding._check_inputs(peer, cp, payers)

    with ThreadPoolExecutor(4) as pool:
        rows = list(pool.map(read, clients, expected))
    confirm_unlocked(clients, expected, identity, cp, parents, [r[0] for r in rows[0]])
    require(all(same(batch, rows[0]) for batch in rows), "different selected inputs")
    return rows[0]


def propose(clients, expected, identity, *, point_at_review, virtual_parents, requests, pools, excluded):
    # Keep caller-owned request data and expected pins immutable during
    # parallel reads even if they are references into a live supervisor.
    clients = tuple(clients)
    expected, identity, point_at_review, virtual_parents, requests, pools, excluded = deepcopy(
        (expected, identity, point_at_review, virtual_parents, requests, pools, excluded))
    reference, protected = resources._reference()
    slots = _slots(requests, reference)
    require(type(pools) is dict and pools.keys() == slots.keys(), "different payer pools")
    protected = protected.union(_points(excluded))
    opening = funding.opening_inputs()
    offers, payers = {}, {}
    for payer, entries in sorted(pools.items()):
        points = _points(entries)
        require(offers.keys().isdisjoint(points), "outpoint offered by different payers")
        offers.update(points)
        payers[payer] = sorted(points.keys() - protected)
    for key, (payer, _, _) in opening.items():
        payers.setdefault(payer, []).append(key)
    rows = _read(clients, expected, identity, point_at_review, virtual_parents, payers)
    funding.verify_opening(rows, opening)
    coins = {}
    for key, payer, amount, _, _ in rows:
        if key not in opening:
            require(key in offers and key not in protected, "unexpected input")
            coins.setdefault(payer, []).append((amount, key))
    chosen = _assign(slots, coins)
    count = sum(map(len, slots.values()))
    request_digest = funding.digest(dict(requests=requests, pools=pools, excluded=excluded))
    result = dict(requestSha256=request_digest, ordinaryKeyEstimateSompi=reference["ordinaryKeyEstimateSompi"],
                  authorityDocumentsChecked=False, archivePathsVerified=False, runtimeConfigurationInstalled=False,
                  point=point_at_review, virtualParents=virtual_parents, profile=identity,
                  peers=expected, inputSha256=funding.digest(rows), openingInputsVerified=True,
                  candidatesChecked=len(rows)-len(opening), protectedExcluded=len(offers.keys() & protected),
                  requested=count, matched=len(chosen), complete=len(chosen) == count,
                  diagnosticOnly=True, journalReservationsVerified=False, signingAuthorized=False,
                  paymentAuthorized=False, inputsReserved=False, nativeAdmissionConfirmed=False,
                  submitted=False, recurringFeeQuoteSompi=None, worksheet=None)
    if not result["complete"]:
        return result
    sheet = resources._blank(reference["seats"])
    by_seat = {r["seat"]: r for r in requests}
    assignments = []
    for row in sheet["seats"]:
        seat = row["seat"]
        spec = by_seat[seat]
        selected = [chosen[seat, i] for i in range(len(spec["inputLimitsSompi"]))]
        require(all(funding.carrier_room(n, spec["feeCapSompi"]) for _, n in selected),
                "selected offer exceeds single-input storage or dust bounds")
        row.update(feeCapSompi=spec["feeCapSompi"], authorizedSources=[offers[k] for k, _ in selected])
        assignments.append(dict(seat=seat, bond=row["bond"], payer=spec["payer"],
                                inputLimitsSompi=spec["inputLimitsSompi"],
                                minimumOfferAtCapSompi=funding.offer_minimum(spec["feeCapSompi"]),
                                storageMassAtCap=[funding.change_storage_mass(n, spec["feeCapSompi"]) for _, n in selected],
                                selectedSompi=[n for _, n in selected], totalSompi=sum(n for _, n in selected)))
    resources.prepare(sheet)  # Same no-reuse and roster rules as the unsigned draft.
    return dict(result, worksheet=sheet, assignments=assignments)
