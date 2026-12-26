"""Independent replay of one controlled, otherwise idle MOE3 market on four peers.

The before image must include every open order in the trial. Compare the actual
selected state after clearing, without relying on the node's clearing math.
"""
from collections import defaultdict
from hashlib import blake2b
import json

from protected_claim_observation import consensus_params_id, hash64, require, unsigned

PERIOD = 360_000
POOL = ("virtualSompi", "realSompi", "seedFloorSompi", "inventoryAtoms",
        "holderAtoms", "retiredAtoms", "issuedAtoms")


def decimal(x, bits=128):
    require(isinstance(x, str) and x.isascii() and x.isdigit() and str(int(x)) == x,
            "invalid asset amount")
    return unsigned(int(x), bits)


def raw(h):
    return bytes.fromhex(hash64(h))


def le(value, width=8):
    return unsigned(value, width * 8).to_bytes(width, "little")


def digest(domain, data):
    return blake2b(data, key=b"MISAKA/auction/" + domain + b"/v1").hexdigest()


def canonical(value):
    return json.dumps(value, sort_keys=True, allow_nan=False, separators=(",", ":"))


def check_snapshot(row, stage, *, listing=False):
    view, positions = row["order"], row["position"]
    tip, root = hash64(view["selected"]), hash64(view["root"])
    require(hash64(view["committedBy"]) != tip and view["explicitHeader"] is True, "missing witness")
    consensus_params_id(view["paramsId"])
    unsigned(view["daa"])
    snap = view["auction"]
    if listing:
        require(snap["contract"] == "listing-clob-v1" and snap["period"] is None, "wrong stage contract")
    else:
        require(unsigned(snap["elapsedMs"]) // PERIOD == unsigned(snap["period"]), "wrong auction clock")
    rules, orders = snap["rules"], snap["orders"]
    require(0 < len(orders) <= unsigned(rules["maxOrders"], 32), "wrong order count")
    require(unsigned(snap["openOrders"]) == (len(orders) if stage == "open" else 0),
            "need an isolated round with no unobserved open orders")
    owners, models = set(), set()
    for key, order in orders.items():
        hash64(key)
        require(order["status"] == stage and type(order["buy"]) is bool, "unexpected order stage")
        require(0 < unsigned(order["lots"]) <= unsigned(rules["maxLots"]), "invalid quantity")
        owners.add(hash64(order["owner"]))
        if stage == "open":
            require(unsigned(order["period"]) == (int(row["market"]["auction"]["signedPeriod"]) if listing else snap["period"]), "wrong opening period")
            require(type(order["registered"]) is bool, "missing creator class")
            require(0 < unsigned(order["tick"], 32) <= unsigned(rules["maxTick"], 32), "invalid limit")
            models.add(hash64(order["model"]))
        else:
            models.add(hash64(order["clearing"]["model"]))
    require(len(models) == 1 and owners == set(positions), "need every owner from one market")
    pools = set()
    for p in positions.values():
        require(p["parent"] == tip and p["root"] == root and p["model"] in models,
                "POSITION on another branch")
        require(p["quantityProfile"] == "MOE3" and p["decimals"] == 8, "wrong unit")
        pools.add(tuple(decimal(p[name]) for name in POOL))
        decimal(p["nextNonce"], 64)
        decimal(p["allowanceAtoms"])
    require(len(pools) == 1, "different pools at the same parent")
    pool = pools.pop()
    virtual, real, seed, inventory, held, retired, issued = pool
    require(real >= seed and inventory > 0 and inventory + held + retired == issued
            and sum(decimal(p["balanceAtoms"]) for p in positions.values()) <= held,
            "supply or reserve mismatch")
    require(0 < unsigned(real + virtual, 128), "invalid reserve")
    return pool


def check_reservations(orders, rules, open_count, burn_only=False):
    """Cash is global per owner, POSITION is local to the model.

    An ID query may omit other live orders. Require identical totals on
    repeated rows and exact equality only if all live orders are present.
    """
    cap = unsigned(rules["maxTick"], 32)
    lot = decimal(rules["lotAtoms"])
    limit = unsigned(rules["maxLots"])
    require(0 < len(orders) <= unsigned(open_count) <= unsigned(rules["maxOrders"], 32)
            and 0 < cap and 0 < lot and 0 < limit and limit * cap * 100 < 2**64
            and limit * lot < 2**128, "invalid listing capacity")
    origin = next(iter(orders.values()))["registered"]
    require(type(origin) is bool and type(burn_only) is bool, "invalid market terms")
    registered = origin and not burn_only
    unit = 94 if registered else 95
    known = defaultdict(int)
    totals = {}
    sides = {}
    volume = 0
    for o in orders.values():
        owner, buy = hash64(o["owner"]), o["buy"]
        lots, tick = unsigned(o["lots"]), unsigned(o["tick"], 32)
        volume += lots
        require(o["registered"] is origin and type(buy) is bool
                and lots and volume <= limit and 0 < tick <= cap, "invalid listing order")
        require(sides.setdefault(owner, buy) is buy, "same owner on both sides")
        gross = lots * (tick * 100 if buy else cap * unit)
        # A seller may receive the rounding remainder of an aggregated fee.
        fee = gross // 20 if buy else (gross + 19) // 20
        if registered:
            fee += gross // 100 if buy else (gross + 99) // 100
        require(unsigned(o["maxFeeSompi"]) >= fee, "fee exceeds authority")
        known[owner] += gross if buy else lots * lot
        pair = decimal(o["ownerReservedSompi"]), decimal(o["ownerReservedModelAtoms"])
        require(totals.setdefault(owner, pair) == pair, "different totals for one owner")
    for owner, n in known.items():
        cash, atoms = totals[owner]
        expected = (n, 0) if sides[owner] else (0, n)
        require(cash % 100 == 0 and atoms % lot == 0 and (not sides[owner] or not atoms)
                and cash >= expected[0] and atoms >= expected[1]
                and (len(orders) < open_count or (cash, atoms) == expected), "reservation mismatch")
    return registered


def book_commitment(snap, pool, *, next_clock=b"", listing_period=None):
    orders, rules = snap["orders"], snap["rules"]
    first = next(iter(orders.values()))
    model = raw(first["model"])
    period = le(snap["period"] if listing_period is None else listing_period)
    registered = check_reservations(orders, rules, snap["openOrders"], snap.get("burnOnly", False))
    lot = decimal(rules["lotAtoms"])
    book = bytearray(model + period + le(lot, 16) + le(rules["maxTick"], 4)
                     + le(rules["maxOrders"], 4) + le(rules["maxLots"]) + le(len(orders), 4))
    pending = bytearray()
    for key, o in sorted(orders.items()):
        owner, buy = raw(o["owner"]), o["buy"]
        lots, tick, fee, expires = le(o["lots"]), le(o["tick"], 4), le(o["maxFeeSompi"]), le(o["expiresMs"])
        book += raw(key) + owner + bytes([not buy]) + lots + tick + expires + fee
        pending += model + owner + le(o["period"]) + bytes([buy]) + tick + lots + fee + expires
        pending += le(o["deadlineDaa"]) + bytes([registered])
    return digest(b"input", book + pending + b"".join(le(v, 16) for v in pool) + next_clock)


def price_grid(orders, pool, lot, maximum, unit, minimum=1, *, allow_empty=False):
    # Exhaustive price oracle for the controlled fixture, never run on node threads.
    virtual, real, floor, inventory, *_ = pool
    x = virtual + real
    best = None
    for tick in range(minimum, maximum + 1):
        p = tick * unit
        demand = sum(o["lots"] for o in orders.values() if o["buy"] and o["tick"] >= tick)
        supply = sum(o["lots"] for o in orders.values() if not o["buy"] and o["tick"] <= tick)
        crossed = min(demand, supply)
        # Solve (x +/- price*n)*(inventory -/+ lot*n) >= x*inventory for n.
        diff = p * inventory - x * lot
        if demand > supply:
            delta = min(demand - supply, max(0, diff // (p * lot)),
                        (inventory - 1) // lot, ((1 << 128) - 1 - x) // p)
        else:
            delta = -min(supply - demand, max(0, -diff // (p * lot)), (real - floor) // p)
        score = (crossed + abs(delta), crossed, -abs(diff), -tick)
        if best is None or score > best[0]:
            best = (score, tick, crossed, delta)
    if best and best[0][0] == 0 and allow_empty:
        return 0, 0, 0
    require(best and best[0][0] > 0, "expected a positive clearing")
    return best[1:]


def allocate(orders, buy, tick, count):
    levels = defaultdict(lambda: defaultdict(list))
    for key, o in sorted(orders.items()):
        if o["buy"] == buy and (o["tick"] >= tick if buy else o["tick"] <= tick):
            levels[o["tick"]][o["owner"]].append((key, o["lots"]))
    fills = {}
    for price in sorted(levels, reverse=buy):
        owners = levels[price]
        sizes = {owner: sum(v for _, v in rows) for owner, rows in owners.items()}
        total = sum(sizes.values())
        take = min(total, count)
        quota = {k: divmod(take * v, total) for k, v in sizes.items()}
        extra = take - sum(n for n, _ in quota.values())
        for i, owner in enumerate(sorted(owners, key=lambda k: (-quota[k][1], k))):
            remaining = quota[owner][0] + (i < extra)
            for key, size in owners[owner]:
                fills[key] = min(size, remaining)
                remaining -= fills[key]
        count -= take
    require(count == 0, "allocation shortfall")
    return fills


def audit(before, after, *, switch=False):
    pool = check_snapshot(before, "open", listing=switch)
    end = check_snapshot(after, "closed", listing=switch)
    a, b = before["order"], after["order"]
    require(a["paramsId"] == b["paramsId"] and a["selected"] != b["selected"]
            and a["root"] != b["root"] and a["daa"] <= b["daa"], "no selected transition")
    start, finish = a["auction"], b["auction"]
    orders, results = start["orders"], finish["orders"]
    rules = start["rules"]
    require(canonical(rules) == canonical(finish["rules"]) and set(orders) == set(results),
            "order set or rules changed")
    if switch:
        from auction_stage import SPAN, check_stage
        old, new = before["market"]["auction"], after["market"]["auction"]
        for image in (before, after):
            check_stage(old["model"], list(orders), image["order"], image["market"], image["position"])
        period = old["settledRounds"]
        require(period < 40 and new["settledRounds"] == period + 1 and old["openedMs"] == new["openedMs"]
                and old["listingBlock"] == new["listingBlock"], "wrong listing interval")
        if period == 39:
            require(new["levels"] == [], "expected an empty continuous book")
        else:
            require(new["phase"] == "open" and old["priceBand"] == new["priceBand"]
                    and old["referenceTick"] == new["referenceTick"] and new["indication"]["lots"] == 0,
                    "expected the next empty listing round")
        # Only the immediate post-close parent authenticates the transition
        # clock. A later sample cannot be substituted even with no new fills.
        require(next(iter(results.values()))["clearing"]["block"] == b["selected"], "need the transition block")
        clock = (raw(new["model"])+raw(new["listingBlock"])+le(new["openedMs"])
                 +le(finish["elapsedMs"])+bytes([period + 1, 0, 0]))
        duration, elapsed = SPAN, new["elapsedMs"]
        low, high = old["priceBand"]
        require(high <= rules["maxTick"] and all(low <= o["tick"] <= high for o in orders.values()), "wrong price band")
        root = book_commitment(start, pool, next_clock=clock, listing_period=period)
    else:
        require(finish["period"] > start["period"], "unchanged period")
        period, duration, elapsed = start["period"], PERIOD, finish["elapsedMs"]
        low, high = 1, rules["maxTick"]
        root = book_commitment(start, pool)
    first = next(iter(orders.values()))
    model = first["model"]
    burn_only = start.get("burnOnly", False)
    require(type(burn_only) is bool and finish.get("burnOnly", False) is burn_only,
            "changed or incompatible book fee schedule")
    registered = first["registered"] and not burn_only
    c = next(iter(results.values()))["clearing"]
    receipt = digest(b"receipt", raw(c["block"]) + raw(model) + period.to_bytes(8, "big") + raw(root))
    require(c["model"] == model and unsigned(c["period"]) == period
            and c["inputRoot"] == root and c["receipt"] == receipt, "wrong book or receipt")
    lot = decimal(rules["lotAtoms"])
    # If expiry lies between close and observation the observer cannot infer
    # eligibility. Require the actual close parent in that case.
    eligible = {}
    for key, o in orders.items():
        if switch and (o["expiresMs"] < elapsed or o["deadlineDaa"] < b["daa"]):
            # Strictly pinned to the actual closing block, so both clocks are known.
            continue
        if o["expiresMs"] < (period + 1) * duration or o["deadlineDaa"] < a["daa"]:
            continue
        require(o["expiresMs"] >= elapsed and o["deadlineDaa"] >= b["daa"],
                "ambiguous expiry, observe at close or extend the trial order window before signing")
        eligible[key] = o
    unit = 94 if registered else 95
    if switch:
        # The display removes orders expiring before the scheduled close.
        # Actual settlement also sees DAA expiry and any clock overshoot.
        quoted = {k: o for k, o in orders.items() if o["expiresMs"] >= (period + 1) * duration}
        quote = price_grid(quoted, pool, lot, high, unit, low, allow_empty=True)
        k, m, n = quote
        require((old["indication"]["tick"], old["indication"]["lots"]) == (k or None, m + abs(n)),
                "incorrect aggregate indication")
        result = quote if quoted == eligible else price_grid(eligible, pool, lot, high, unit, low, allow_empty=True)
    else:
        result = price_grid(eligible, pool, lot, high, unit, low)
    tick, cross, delta = result
    price = unit * tick
    require((unsigned(c["priceSompi"]), unsigned(c["crossedLots"]), unsigned(c["poolLots"]))
            == (price, cross, abs(delta)), "wrong clearing price or volume")
    fills = allocate(eligible, True, tick, cross + max(0, delta))
    fills.update(allocate(eligible, False, tick, cross + max(0, -delta)))
    virtual, real, seed, inventory, held, retired, issued = pool
    require(end == (virtual, real + delta * price, seed, inventory - delta * lot,
                    held + delta * lot, retired, issued), "wrong liquidity movement")
    require((end[0] + end[1]) * end[3] >= (virtual + real) * inventory, "pool product decreased")

    out = bytearray(le(len(orders), 4))
    credits, sales, releases = defaultdict(int), defaultdict(int), defaultdict(int)
    paid = burn = creator = refunded = 0
    for key, o in sorted(orders.items()):
        r = results[key]
        owner, buy, n = o["owner"], o["buy"], fills.get(key, 0)
        require((r["owner"], r["buy"], r["lots"]) == (owner, buy, o["lots"])
                and canonical(r["clearing"]) == canonical(c), "different order or clearing")
        cash = atoms = 0
        if buy:
            gross = n * tick * 100
            cash = o["lots"] * o["tick"] * 100 - gross
            paid += gross
            refunded += cash
            burn += gross // 20
            creator += registered * (gross // 100)
            if n:
                credits[owner] += n * lot
        else:
            atoms = (o["lots"] - n) * lot
            releases[owner] += atoms
            if n:
                sales[owner] += n * price
        require((unsigned(r["filledLots"]), unsigned(r["releasedSompi"]), decimal(r["releasedAtoms"]))
                == (n, cash, atoms), "wrong fill or residual")
        out += raw(key) + le(n) + le(cash) + le(atoms, 16)
    # Seller fees are rounded once per owner across all their fills.
    net = {}
    for owner, gross in sales.items():
        fee, leg = gross // 20, registered * (gross // 100)
        burn += fee
        creator += leg
        net[owner] = gross - fee - leg
    recipients = sorted(set(credits) | set(net))
    out += le(len(recipients), 4)
    for owner in recipients:
        out += raw(owner) + le(net.get(owner, 0)) + le(credits.get(owner, 0), 16)
    require(digest(b"fills", out) == c["fillsRoot"], "incorrect fill commitment")
    require(burn == unsigned(c["burnSompi"]) and creator == unsigned(c["creatorSompi"])
            and paid == sum(net.values()) + burn + creator + delta * price, "fee or cash mismatch")
    for owner, p in before["position"].items():
        q = after["position"][owner]
        require(decimal(q["balanceAtoms"]) == decimal(p["balanceAtoms"]) + releases[owner] + credits[owner]
                and q["nextNonce"] == p["nextNonce"] and q["allowanceAtoms"] == p["allowanceAtoms"],
                "owner balance, nonce or allowance mismatch")
    return dict(receipt=receipt, inputRoot=root, fillsRoot=c["fillsRoot"], period=period, model=model,
                priceSompi=price, crossedLots=cross, poolSoldLots=delta, paidSompi=paid,
                refundSompi=refunded, sellerProceedsSompi=net, burnSompi=burn, creatorSompi=creator)


def require_four_peers(rows):
    # A restarted node may have a new ID. Each observation still needs four
    # distinct, nonempty IDs in the same representation as the RPC response.
    peers = [row.get("peer") for row in rows]
    require(len(peers) == 4 and all(isinstance(p, str) and p and p == p.strip() for p in peers)
            and len(set(peers)) == 4, "need four distinct peer IDs")


def verify_capture(data, stage, *, switch=False):
    if not switch:
        require(data["stage"] == stage, "unexpected capture stage")
    genesis = hash64(data["genesis"])
    rows = data["observations"]
    require_four_peers(rows)
    for r in rows:
        require(r["genesis"] == genesis, "wrong chain")
        require(("market" in r) == switch, "mixed settlement contract")
        for field in (("order", "position", "market") if switch else ("order", "position")):
            require(canonical(r[field]) == canonical(rows[0][field]), "different selected " + field)
    if switch:
        phase = rows[0]["market"]["auction"]["phase"]
        require(data["stage"] == ("continuous" if phase == "continuous" else "listing")
                and (stage == "closed" or phase != "continuous"), "unexpected capture stage")
    pool = check_snapshot(rows[0], stage, listing=switch)
    if not switch and stage == "open":
        book_commitment(rows[0]["order"]["auction"], pool)
    return rows[0]


def verify_pair(start, end):
    switch = start["stage"] == "listing"
    a, b = verify_capture(start, "open", switch=switch), verify_capture(end, "closed", switch=switch)
    require(start["genesis"] == end["genesis"] and
            {r["peer"] for r in start["observations"]} == {r["peer"] for r in end["observations"]},
            "peer set or genesis changed")
    return audit(a, b, switch=switch)
