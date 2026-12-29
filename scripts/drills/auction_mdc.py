"""Replay one isolated, first market burn on the selected branch via authenticated auction views."""
import hashlib
import json
from pathlib import Path
import subprocess

from auction_stage import replay_switch
from auction_round import canonical, decimal, verify_pair
from protected_claim_observation import block_read, chain_read, hash64, require, unsigned
from testnet12_tx_observations import read_generation

TICK = 120_000
DAY = 720
WEEK = 7 * DAY


def trial(pinned, *, listing=False):
    path, digest = pinned
    with Path(path).open("rb") as stream:
        raw = stream.read(65537)
    require(len(raw) <= 65536 and hashlib.sha256(raw).hexdigest() == digest, "wrong trial digest")
    doc = json.loads(raw)
    policy = doc["market"]["mdc"]
    require(isinstance(policy, dict) and set(policy) == {"base_7_days", "supply_limit", "max_events", "maturity_daa"},
            "expected weekly MDC profile")
    n = unsigned(policy["max_events"], 32)
    if listing:
        market = doc["market"]
        band = market.get("listing")
        require(doc["version"] == 6 and n == 0 and isinstance(band, dict)
                and set(band) == {"low", "reference", "high", "max_matches"},
                "expected a v6 listing with rolling MDC")
        require(0 < unsigned(band["low"], 32) <= unsigned(band["reference"], 32)
                <= unsigned(band["high"], 32) <= unsigned(market["max_tick"], 32)
                and 0 < unsigned(band["max_matches"], 32) <= unsigned(market["max_orders"], 32) <= 256,
                "invalid listing limits")
    else:
        require(doc["market"].get("listing") is None and
                ((doc["version"] == 4 and 1 <= n <= 4096) or (doc["version"] == 5 and n == 0)),
                "wrong MDC accounting version")
    require(WEEK <= unsigned(policy["base_7_days"]) <= (2**64 - 1) // 5
            and unsigned(policy["supply_limit"]) > 0 and unsigned(policy["maturity_daa"]) > 0,
            "invalid trial limits")
    return policy


def check_view(view, policy, burn, credited_tick, *, listing=False):
    snap = view["auction"]
    ms = unsigned(snap["elapsedMs"])
    # All markets share the global MDC clock. Listing rounds have per-model
    # epochs, and continuous trading has no auction period at all.
    if listing:
        require(snap.get("contract") == "listing-clob-v1" and snap["period"] is None, "wrong ledger clock")
    else:
        require("contract" not in snap and ms // (3*TICK) == unsigned(snap["period"]), "incorrect market clock")
    tick = ms // TICK
    row = snap["mdcTrial"]
    generated, rem = divmod(4 * burn, 5) if credited_tick is not None else (0, 0)
    require(decimal(row["generated"]) == generated and unsigned(row["remainderFifths"]) == rem,
            "unexpected burn credit or remainder")
    age = tick - credited_tick if credited_tick is not None else 0
    require(age >= 0, "reversed credit clock")
    base7 = policy["base_7_days"]
    k = tick % WEEK
    base = (k+1)*base7//WEEK - k*base7//WEEK
    released = generated * min(age, DAY) // DAY
    past = generated * min(max(age-1, 0), DAY) // DAY
    extra = min(released-past, 4*base)
    used = decimal(row["used"])
    expired = decimal(row["expired"])
    # No deferred reservation in the simultaneous debit/issue contract.
    active = used + expired - past
    paid = unsigned(row["issued7d"])
    issued = unsigned(row["issued"])
    require(unsigned(row["base"]) == base and unsigned(row["extra"]) == extra
            and 0 <= active <= extra and expired <= past and used <= issued,
            "wrong release, consumption or expiry")
    require(unsigned(row["reserved"]) == 0 and unsigned(row["reserved7d"]) == paid
            and paid <= min(issued, base7*5) and issued <= policy["supply_limit"]
            and (tick >= WEEK or (paid == issued and issued-used <= (k+1)*base7//WEEK)), "issuance window mismatch")
    # Current and historical extra usage each require the full base in
    # their own tick. In this first-burn trial all extra usage is still in
    # the rolling window until the earliest eligible tick can age out.
    past_used = used - active
    prior_base = max(base7 // WEEK, (past_used + 3) // 4) if past_used else 0
    current_min = base if active else max(0, issued - used - tick * base7 // WEEK)
    recent_prior = prior_base + past_used if age <= WEEK else 0
    current_max = min(base, issued - used - prior_base, paid - active - recent_prior)
    require(current_min <= current_max, "base and extra cannot share issued atoms")
    # A supply or moving-window limit can conceal part of the tick balance.
    left = min(policy["supply_limit"]-issued, 5*base7-paid)
    available = unsigned(row["available"])
    budget = base + extra - active
    require(min(left, budget-current_max) <= available <= min(left, budget-current_min),
            "available amount outside budget")
    return dict(elapsedMs=ms, tick=tick, age=age, generated=generated, used=used, expired=expired,
                extra=extra, issued=issued, available=available, issued7d=paid)


def verify_credit(conn, cmd, opening, closing, start, identity, policy):
    settlement = verify_pair(opening, closing)
    burn = settlement["burnSompi"]
    first = opening["observations"][0]["order"]
    last = closing["observations"][0]["order"]
    require(burn > 0 and identity in {r["peer"] for r in opening["observations"]}
            and start[2:] == (opening["genesis"], first["paramsId"]), "wrong credit trial or peer")
    listing = opening["stage"] == "listing"
    opening_totals = check_view(first, policy, burn, None, listing=listing)
    check_view(last, policy, burn, None, listing=listing)
    history = [first["selected"]] + chain_read(conn, first["selected"], 65536, tip=start[1],
                                               include_transactions=False)["addedChainBlockHashes"]
    block = next(iter(last["auction"]["orders"].values()))["clearing"]["block"]
    left = history.index(last["selected"])
    right = len(history)-2
    require(history[1] == first["committedBy"] and 0 < history.index(block) <= left < right
            and history[left+1] == last["committedBy"], "clearing or witness left selected interval")
    if listing:
        replay_switch(cmd, opening, closing)
    else:
        replay = json.loads(subprocess.check_output([*cmd, "--commitment-block", history[1]], timeout=60))
        require(canonical(replay) == canonical(first), "retained opening differs from replay")
    source = unsigned(block_read(conn, block)["header"]["daaScore"])
    cache = {}

    def read(i):
        if i not in cache:
            parent, witness = history[i:i+2]
            view = json.loads(subprocess.check_output([*cmd, "--commitment-block", witness], timeout=60))
            require(view["explicitHeader"] is True and view["selected"] == parent
                    and view["committedBy"] == witness and view["paramsId"] == start[3]
                    and canonical(view["auction"]["orders"]) == canonical(last["auction"]["orders"]),
                    "credit source or chain changed")
            hash64(view["root"])
            require(unsigned(view["daa"]) == unsigned(block_read(conn, parent)["header"]["daaScore"])
                    and block_read(conn, witness)["verboseData"]["selectedParentHash"] == parent,
                    "wrong selected DAA or parent")
            cache[i] = view
        return cache[i]

    def credited(i):
        mdc = read(i)["auction"]["mdcTrial"]
        return decimal(mdc["generated"]) > 0 or unsigned(mdc["remainderFifths"]) > 0

    require(canonical(read(left)) == canonical(last), "retained close differs from replay")
    tip = read(right)
    require(credited(right), "await selected protection and burn maturity")
    # Lifetime generated credit is monotone on the pinned branch. The initial
    # zero and final 4/5 equality include the fifths remainder.
    while right-left > 1:
        mid = (left+right)//2
        if credited(mid):
            right = mid
        else:
            left = mid
    before, admitted = read(left), read(right)
    require(admitted["daa"] >= source + policy["maturity_daa"], "premature credit")
    tick = unsigned(admitted["auction"]["elapsedMs"]) // TICK
    prior, prior_daa, observed = opening_totals, unsigned(first["daa"]), []
    for i, view in sorted(cache.items()):
        result = check_view(view, policy, burn, tick if i >= right else None, listing=listing)
        # New issuance and consumption are simultaneous. The amount already
        # retired from the rolling window can never decrease on one branch.
        minted = result["issued"] - prior["issued"]
        require(view["daa"] >= prior_daa and result["elapsedMs"] >= prior["elapsedMs"]
                and 0 <= result["used"] - prior["used"] <= minted
                and result["issued7d"] - prior["issued7d"] <= minted
                and result["expired"] >= prior["expired"]
                and (result["tick"] != prior["tick"] or result["expired"] == prior["expired"]),
                "clock or lifetime totals reversed")
        prior_daa = view["daa"]
        observed.append(dict(selected=view["selected"], witness=view["committedBy"], root=view["root"],
                             daa=view["daa"], **result))
        prior = result
    current = read_generation(conn)
    require(current[0][3:] == start[0][3:] and conn.call("getInfo")["p2pId"] == identity,
            "node or import changed")
    if current[1] != start[1]:
        chain_read(conn, start[1], 4096, tip=current[1], include_transactions=False)
    require(read_generation(conn) == current, "chain moved during final credit check")
    return dict(peer=identity, credit=dict(receipt=settlement["receipt"], burnSompi=burn, sourceDaa=source,
                before=before["selected"], admitted=admitted["selected"], generation=tick,
                observedAt=tip["selected"], observations=observed))
